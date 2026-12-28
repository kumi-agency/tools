use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::{env, fs, thread};

use serde_json::Value;

use super::wire::{self, CONFIRMED, END, ERROR, EXIT, OUT, PING, REFUSED, Sender};

pub struct Server {
    pub port: u16,
    is_over: Arc<AtomicBool>,
}

struct Machine {
    root: PathBuf,
    home: PathBuf,
    shell: Option<String>,
    forwards: bool,
}

impl Server {
    pub fn start(root: &Path, home: &Path, settings: &str) -> Self {
        let mut lines = settings.lines();
        let machine = Arc::new(Machine {
            root: root.to_owned(),
            home: home.to_owned(),
            shell: lines.find_map(|line| Some(line.strip_prefix("Shell ")?.to_owned())),
            forwards: !settings.contains("AllowTcpForwarding no"),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let is_over = Arc::new(AtomicBool::new(false));
        let ends = Arc::clone(&is_over);
        thread::spawn(move || {
            for stream in listener.incoming() {
                if ends.load(Ordering::SeqCst) {
                    return;
                }
                let machine = Arc::clone(&machine);
                thread::spawn(move || machine.serve(stream.unwrap()));
            }
        });
        Self { port, is_over }
    }

    pub fn stop(&self) {
        self.is_over.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

impl Machine {
    fn serve(&self, mut stream: TcpStream) {
        let _ = stream.set_nodelay(true);
        let Ok(wanted) = wire::line(&mut stream) else {
            return;
        };
        let wanted: Value = serde_json::from_str(&wanted).unwrap();
        let keys = fs::read(self.root.join("authorized")).unwrap_or_default();
        let answer = if keys.is_empty() { "denied" } else { "welcome" };
        if writeln!(stream, "{answer}").is_err() || keys.is_empty() {
            return;
        }
        match wanted["target"].as_str() {
            Some(target) => self.forward(stream, target),
            None => self.run(stream, wanted["command"].as_str().unwrap()),
        }
    }

    fn forward(&self, mut stream: TcpStream, target: &str) {
        let to = Arc::new(Sender::new(&stream));
        if !self.forwards {
            let _ = to.send(REFUSED, b"administratively prohibited: open failed");
            return;
        }
        let Ok(mut far) = TcpStream::connect(target) else {
            let _ = to.send(REFUSED, b"connect failed: Connection refused");
            return;
        };
        let _ = to.send(CONFIRMED, b"");
        let back = thread::spawn({
            let (from, to) = (far.try_clone().unwrap(), Arc::clone(&to));
            move || {
                let _ = to.copy(from, OUT);
                let _ = to.send(END, b"");
            }
        });
        loop {
            match wire::receive(&mut stream) {
                Ok((OUT, content)) if far.write_all(&content).is_err() => break,
                Ok((PING, _)) => drop(to.send(PING, b"")),
                Ok((END, _)) => {
                    let _ = far.shutdown(Shutdown::Write);
                    let _ = back.join();
                    break;
                }
                Ok(_) => {}
                Err(_) => {
                    let _ = far.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
        let _ = to.send(EXIT, &0_i32.to_le_bytes());
    }

    fn run(&self, mut stream: TcpStream, command: &str) {
        let mut child = self.command(command).spawn().unwrap();
        let _group = Group::of(&child);
        let to = Arc::new(Sender::new(&stream));
        let send = |from: Box<dyn Read + Send>, kind: u8| {
            let to = Arc::clone(&to);
            thread::spawn(move || drop(to.copy(from, kind)))
        };
        let threads = [
            send(Box::new(child.stdout.take().unwrap()), OUT),
            send(Box::new(child.stderr.take().unwrap()), ERROR),
        ];
        let input = Arc::new(Mutex::new(child.stdin.take()));
        let child = Arc::new(Mutex::new(child));
        thread::spawn({
            let (to, child) = (Arc::clone(&to), Arc::clone(&child));
            move || {
                for thread in threads {
                    let _ = thread.join();
                }
                let code = child.lock().unwrap().wait().unwrap().code().unwrap_or(255);
                let _ = to.send(EXIT, &code.to_le_bytes());
            }
        });
        loop {
            match wire::receive(&mut stream) {
                Ok((OUT, content)) => {
                    let mut input = input.lock().unwrap();
                    if input
                        .as_mut()
                        .is_some_and(|input| input.write_all(&content).is_err())
                    {
                        *input = None;
                    }
                }
                Ok((PING, _)) => drop(to.send(PING, b"")),
                Ok((END, _)) => *input.lock().unwrap() = None,
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }

    fn command(&self, text: &str) -> Command {
        let (shell, option) = match (&self.shell, cfg!(windows)) {
            (Some(shell), _) => (shell.as_str(), "-c"),
            (None, true) => ("cmd", "/c"),
            (None, false) => ("sh", "-c"),
        };
        let mut command = Command::new(shell);
        command.arg(option);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(&mut command, format!("\"{text}\""));
        #[cfg(unix)]
        command.arg(text);
        let git = Path::new(r"C:\Program Files\Git\usr\bin").to_owned();
        let path = env::var_os("PATH").unwrap_or_default();
        let path = [self.home.join("bin")]
            .into_iter()
            .chain(env::split_paths(&path))
            .chain(cfg!(windows).then_some(git));
        #[cfg(windows)]
        for (name, folder) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
            let usual = Path::new(&env::var_os("USERPROFILE").unwrap()).join(folder);
            command.env(name, env::var_os(name).unwrap_or(usual.into()));
        }
        command
            .current_dir(&self.home)
            .env("PATH", env::join_paths(path).unwrap())
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("ComSpec", super::HELPER)
            .env("ARC_TEST_VARIABLES", "own")
            .env("MSYS2_ARG_CONV_EXCL", "*")
            .env("SSH_CONNECTION", "127.0.0.1 1 127.0.0.1 2")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

#[cfg(unix)]
struct Group;

#[cfg(unix)]
impl Group {
    fn of(_child: &Child) -> Self {
        Self
    }
}

#[cfg(windows)]
struct Group(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Group {
    fn of(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null;
        use windows_sys::Win32::System::JobObjects::*;

        unsafe {
            let job = CreateJobObjectW(null(), null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let done = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            assert_ne!(done, 0);
            assert_ne!(AssignProcessToJobObject(job, child.as_raw_handle()), 0);
            Self(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Group {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}
