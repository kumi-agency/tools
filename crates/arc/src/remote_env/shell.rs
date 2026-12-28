use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ash::text::Text;

use super::{Environment, Variables, own};
use crate::files;

pub const COMMAND: &str = "__environment";
const LIMIT: Duration = Duration::from_secs(10);
const FIRST_LIMIT: Duration = Duration::from_secs(6);

const OWN: [&str; 13] = [
    "_",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "SSH_CLIENT",
    "SSH_CONNECTION",
    "SSH_TTY",
    "XDG_SESSION_ID",
    "XDG_SESSION_TYPE",
    "XDG_SESSION_CLASS",
    "INVOCATION_ID",
    "SYSTEMD_EXEC_PID",
    ash::process::MARK,
];
pub fn read() -> Environment {
    let shell = env::var_os("SHELL").map(PathBuf::from);
    let shell = shell.filter(|shell| shell.is_file());
    let shell = shell.or_else(|| files::account().map(|account| account.shell));
    let shell = shell.unwrap_or_else(|| "/bin/sh".into());
    let start = Instant::now();
    let tries = [
        (&["-l", "-i", "-c"][..], FIRST_LIMIT),
        (&["-l", "-c"][..], LIMIT),
        (&["-c"][..], LIMIT),
    ];
    let mut problem = String::new();
    for (options, limit) in tries {
        match ask(&shell, options, start + limit) {
            Ok(variables) => {
                let variables = variables.into_iter().filter(|(name, _)| is_shared(name));
                return Environment {
                    variables: variables.collect(),
                    problem: None,
                };
            }
            Err(error) => problem = error.to_string(),
        }
    }
    Environment {
        variables: own(),
        problem: Some(format!(
            "the variables of the login shell are not known, so commands may not find every \
             program: {} {problem}",
            shell.display()
        )),
    }
}

fn is_shared(name: &Text) -> bool {
    !OWN.iter().any(|own| name.as_os_str() == *own)
}

fn ask(shell: &Path, options: &[&str], until: Instant) -> io::Result<Variables> {
    let file = files::state().map_err(io::Error::other)?;
    let file = file.join(format!("environment-{}", files::unique()));
    let program = files::program()?;
    let line = [program.as_os_str(), OsStr::new(COMMAND), file.as_os_str()];
    let mut command = Command::new(shell);
    command
        .args(options)
        .arg(ash::text::command_line(&line))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = command.spawn()?;
    let result = loop {
        if let Ok(Some(variables)) = files::load(&file) {
            break Ok(variables);
        }
        if let Some(status) = child.try_wait()? {
            let found = files::load(&file).ok().flatten();
            break found.ok_or_else(|| io::Error::other(format!("has ended with {status}")));
        }
        if Instant::now() >= until {
            break Err(io::Error::other("did not get ready in time"));
        }
        thread::sleep(Duration::from_millis(5));
    };
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.wait();
    let _ = fs::remove_file(&file);
    result
}

pub fn main(file: Option<OsString>) -> io::Result<()> {
    let file = file.ok_or_else(|| io::Error::other("there is no file to write to"))?;
    files::replace(Path::new(&file), &serde_json::to_vec(&own())?)
}
