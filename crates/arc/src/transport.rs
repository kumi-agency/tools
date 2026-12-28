use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
#[cfg(unix)]
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[cfg(unix)]
use crate::files;
use crate::model::{Error, ErrorCode, printable};

const CONNECT_SECONDS: u32 = 10;
#[cfg(unix)]
const KEEP_SECONDS: u32 = 120;
const MAX_SAID: usize = 8 << 10;
const FAILED: i32 = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reuse {
    Shared,
    Fresh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub host: String,
    pub port: u16,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.host.contains(':') {
            true => write!(f, "[{}]:{}", self.host, self.port),
            false => write!(f, "{}:{}", self.host, self.port),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answers {
    Yes,
    No(String),
}

#[derive(Debug, Clone)]
pub struct Ssh {
    pub destination: String,
    pub is_windows: bool,
}

impl Ssh {
    pub fn new(destination: &str) -> Result<Self, Error> {
        let is_wrong = |c: char| c.is_whitespace() || c.is_control();
        if destination.is_empty() || destination.starts_with('-') || destination.contains(is_wrong)
        {
            return Err(Error::usage(format!(
                "'{}' is no destination for ssh, such as build@10.0.0.7 or a Host of \
                 ~/.ssh/config",
                printable(destination)
            )));
        }
        Ok(Self {
            destination: destination.to_owned(),
            is_windows: false,
        })
    }

    pub fn start(&self, command: &str, reuse: Reuse, compress: bool) -> Result<Stream, Error> {
        let mut ssh = self.command(reuse, "ERROR")?;
        if compress {
            ssh.args(["-o", "Compression=yes"]);
        }
        ssh.arg("--").arg(&self.destination).arg(command);
        set_apart(&mut ssh);
        self.spawn(ssh)
    }

    pub fn connect(&self, target: &Target) -> Result<Stream, Error> {
        self.connect_with(target, Reuse::Shared, "ERROR")
    }

    fn connect_with(&self, target: &Target, reuse: Reuse, log: &str) -> Result<Stream, Error> {
        let mut ssh = self.command(reuse, log)?;
        ssh.args(["-W", &target.to_string()]);
        ssh.arg("--").arg(&self.destination);
        self.spawn(ssh)
    }

    pub fn probe(&self, target: &Target, limit: Duration) -> Result<Answers, Error> {
        let mut stream = self.connect_with(target, Reuse::Fresh, "DEBUG2")?;
        let start = Instant::now();
        loop {
            let has_ended = !matches!(stream.process.child.try_wait(), Ok(None));
            if has_ended {
                stream.process.finish_listening();
            }
            let said = stream.process.said();
            if said.contains(": open confirm") {
                return Ok(Answers::Yes);
            }
            if let Some((_, reason)) = said.split_once(": open failed: ") {
                let reason = reason.lines().next().unwrap_or_default().trim();
                if let Some(reason) = reason.strip_prefix("connect failed: ") {
                    return Ok(Answers::No(reason.to_owned()));
                }
                let message = format!(
                    "the ssh server there forwards no connection to {target}: {reason}\nits \
                     sshd_config decides that, with AllowTcpForwarding and PermitOpen"
                );
                return Err(Error::new(ErrorCode::Forward, message));
            }
            if has_ended {
                let is_reason = |line: &&str| !line.starts_with("debug");
                let said: Vec<&str> = said.lines().filter(is_reason).collect();
                return Err(explain(&self.destination, &said.join("\n")));
            }
            if start.elapsed() > limit {
                return Err(Error::new(ErrorCode::Unreachable, "no answer in time"));
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn command(&self, reuse: Reuse, log: &str) -> Result<Command, Error> {
        let mut ssh = Command::new("ssh");
        ssh.args(["-T", "-o", "BatchMode=yes"])
            .arg("-o")
            .arg(format!("ConnectTimeout={CONNECT_SECONDS}"))
            .args(["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"])
            .args(["-o", "RemoteCommand=none", "-o", "ClearAllForwardings=yes"])
            .arg("-o")
            .arg(format!("LogLevel={log}"))
            .args(self.sharing(reuse)?);
        Ok(ssh)
    }

    fn spawn(&self, mut ssh: Command) -> Result<Stream, Error> {
        ssh.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = ssh.spawn().map_err(cannot_start)?;
        let to = child.stdin.take().expect("it was asked for");
        let from = child.stdout.take().expect("it was asked for");
        let error = child.stderr.take().expect("it was asked for");
        let said = Arc::new(Mutex::new(Vec::new()));
        let listener = thread::spawn({
            let said = Arc::clone(&said);
            move || listen(error, &said)
        });
        Ok(Stream {
            to: Some(to),
            from: Some(from),
            process: Process {
                child,
                said,
                listener: Some(listener),
                destination: self.destination.clone(),
            },
        })
    }

    #[cfg(windows)]
    fn sharing(&self, _reuse: Reuse) -> Result<Vec<OsString>, Error> {
        Ok(Vec::new())
    }

    #[cfg(unix)]
    fn sharing(&self, reuse: Reuse) -> Result<Vec<OsString>, Error> {
        let option = |name: &str, value: OsString| {
            let mut option = OsString::from(format!("{name}="));
            option.push(value);
            ["-o".into(), option]
        };
        if reuse == Reuse::Fresh {
            let none = [
                option("ControlMaster", "no".into()),
                option("ControlPath", "none".into()),
            ];
            return Ok(none.concat());
        }
        if self.shares_already()? {
            return Ok(Vec::new());
        }
        let folder = sockets()?;
        let options = [
            option("ControlMaster", "auto".into()),
            option("ControlPath", folder.join("%C").into()),
            option("ControlPersist", KEEP_SECONDS.to_string().into()),
        ];
        Ok(options.concat())
    }

    #[cfg(unix)]
    fn shares_already(&self) -> Result<bool, Error> {
        let mut ssh = Command::new("ssh");
        ssh.args(["-G", "--"]).arg(&self.destination);
        let output = ssh.stdin(Stdio::null()).output().map_err(cannot_start)?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let message = format!("ssh refuses its settings: {}", printable(said.trim()));
            return Err(Error::new(ErrorCode::Login, message));
        }
        let settings = String::from_utf8_lossy(&output.stdout);
        let path = settings
            .lines()
            .find_map(|line| line.strip_prefix("controlpath "));
        Ok(path.is_some_and(|path| path != "none"))
    }
}

fn cannot_start(error: io::Error) -> Error {
    let message = match error.kind() {
        io::ErrorKind::NotFound => "arc needs ssh, which is not on PATH".to_owned(),
        _ => format!("cannot start ssh: {error}"),
    };
    Error::io(message)
}

#[cfg(unix)]
fn set_apart(command: &mut Command) {
    std::os::unix::process::CommandExt::process_group(command, 0);
}

#[cfg(windows)]
fn set_apart(command: &mut Command) {
    use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;

    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NEW_PROCESS_GROUP);
}

#[cfg(unix)]
fn sockets() -> Result<PathBuf, Error> {
    let folder = PathBuf::from(format!("/tmp/arc-{}", files::user()));
    files::private_folder(&folder)?;
    Ok(folder)
}

fn listen(mut from: impl Read, said: &Mutex<Vec<u8>>) {
    let mut piece = [0; 1024];
    while let Ok(count @ 1..) = from.read(&mut piece) {
        let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
        said.extend(&piece[..count]);
        let extra = said.len().saturating_sub(MAX_SAID);
        said.drain(..extra);
    }
}

pub struct Stream {
    pub to: Option<ChildStdin>,
    pub from: Option<ChildStdout>,
    pub process: Process,
}

pub struct Process {
    child: Child,
    said: Arc<Mutex<Vec<u8>>>,
    listener: Option<JoinHandle<()>>,
    destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub code: Option<i32>,
    pub said: String,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    pub fn wait(&mut self) {
        let _ = self.child.wait();
    }

    pub fn end(&mut self, limit: Duration) -> End {
        let start = Instant::now();
        let code = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(2)),
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break None;
                }
            }
        };
        self.finish_listening();
        End {
            code,
            said: self.said().trim().to_owned(),
        }
    }

    fn finish_listening(&mut self) {
        if let Some(listener) = self.listener.take() {
            let start = Instant::now();
            while !listener.is_finished() && start.elapsed() < Duration::from_millis(100) {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn said(&self) -> String {
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        printable(&String::from_utf8_lossy(&said))
    }

    pub fn failure(&self, end: &End) -> Option<Error> {
        match end.code {
            Some(FAILED) => Some(explain(&self.destination, &end.said)),
            Some(_) => None,
            None => {
                let message = "no answer in time";
                Some(Error::new(ErrorCode::Unreachable, message))
            }
        }
    }
}

fn explain(destination: &str, said: &str) -> Error {
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    let last = last.unwrap_or("ssh has ended without a reason").trim();
    let by_hand = ash::text::command_line(&["ssh", destination]);
    let login = |problem: &str| {
        let message = format!("{problem}\nto log in once by hand, which shows more: {by_hand}");
        Error::new(ErrorCode::Login, message)
    };
    if said.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        return login(
            "the machine has another host key than the one that ssh knows; find out why before \
             you trust it",
        );
    }
    if said.contains("Host key verification failed") {
        return login("ssh does not know the host key of this machine yet, and arc accepts none");
    }
    if said.contains("Permission denied") || said.contains("Too many authentication failures") {
        return login(&format!(
            "ssh cannot log in without asking for something: {last}"
        ));
    }
    let known = [
        ("Connection refused", "connection refused"),
        ("timed out", "connection timed out"),
        (
            "Could not resolve hostname",
            "the name of the host is not known",
        ),
        ("No route to host", "no route to the host"),
        ("Network is unreachable", "the network is unreachable"),
    ];
    let reason = known.iter().find(|(sign, _)| said.contains(sign));
    let reason = reason.map_or(last, |(_, reason)| reason);
    Error::new(ErrorCode::Unreachable, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destination_is_never_an_option() {
        for given in ["", "-oProxyCommand=x", "a b", "a\nb"] {
            assert!(Ssh::new(given).is_err(), "{given:?}");
        }
        for given in ["build@10.0.0.7", "gpu-01", "ssh://a@b:22"] {
            assert!(Ssh::new(given).is_ok(), "{given:?}");
        }
    }

    #[test]
    fn a_failure_says_what_to_do() {
        let code = |said: &str| explain("a@b", said).code;
        let changed = "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key \
                       verification failed.";
        assert_eq!(code(changed), ErrorCode::Login);
        let denied = explain("a@b", "Hello\na@b: Permission denied (publickey).");
        assert_eq!(denied.code, ErrorCode::Login);
        assert!(denied.message.contains("(publickey)"), "{denied}");
        assert!(denied.message.ends_with("ssh a@b"), "{denied}");
        let refused = explain("a", "ssh: connect to host a port 22: Connection refused");
        assert_eq!(refused.code, ErrorCode::Unreachable);
        assert_eq!(refused.message, "connection refused");
        assert_eq!(explain("a", "odd").message, "odd");
    }
}
