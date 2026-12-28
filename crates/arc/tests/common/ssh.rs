#[path = "wire.rs"]
mod wire;

use std::io::{self, ErrorKind, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::exit;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use std::{env, fs, thread};

use serde_json::json;
use wire::{CONFIRMED, END, ERROR, EXIT, OUT, PING, REFUSED, Sender};

fn main() {
    #[cfg(windows)]
    if env::args().nth(1).as_deref() == Some("/D") {
        exit(shell_of_git());
    }
    let own = env::current_exe().unwrap();
    let name = own.file_stem().unwrap().to_str().unwrap();
    if env::args().nth(1).as_deref() == Some("--write-args") {
        let args: String = env::args().skip(3).map(|arg| arg + "\0").collect();
        fs::write(env::args().nth(2).unwrap(), args).unwrap();
        exit(0);
    }
    if name != "ssh" {
        let mut shell = std::process::Command::new("sh");
        shell.arg(own.with_extension("sh"));
        let status = shell.args(env::args().skip(1)).status().unwrap();
        exit(status.code().unwrap_or(255));
    }
    let (mut target, mut is_verbose, mut rest) = (None, false, Vec::new());
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match &*arg {
            "-T" => {}
            "-G" => exit(0),
            "-o" => is_verbose |= args.next().unwrap() == "LogLevel=DEBUG2",
            "-W" => target = args.next(),
            "--" => rest.extend(args.by_ref()),
            _ => fail(&format!("unknown option {arg}")),
        }
    }
    let host = rest.remove(0);
    let root: PathBuf = own.ancestors().nth(3).unwrap().into();
    let port = port_of(&root, &host);
    let known = fs::read_to_string(root.join("known")).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .unwrap_or_else(|_| fail(&format!("ssh: connect to host {host}: Connection refused")));
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let wanted = json!({"command": rest.join(" "), "target": target});
    let begun = writeln!(stream, "{wanted}").and_then(|()| wire::line(&mut stream));
    let answer = begun.unwrap_or_else(|error| match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => fail("Connection timed out"),
        _ => fail("kex_exchange_identification: Connection closed by remote host"),
    });
    if !known.contains(&host) {
        fail("Host key verification failed.");
    }
    if answer != "welcome" {
        fail(&format!("{host}: Permission denied (publickey)."));
    }
    let _ = stream.set_read_timeout(None);
    talk(stream, target.is_some(), is_verbose)
}

fn talk(stream: TcpStream, is_forward: bool, is_verbose: bool) -> ! {
    let to = Arc::new(Sender::new(&stream));
    let (sender, frames) = mpsc::channel();
    let mut from = stream;
    thread::spawn(move || {
        while let Ok(frame) = wire::receive(&mut from) {
            if sender.send(frame).is_err() {
                return;
            }
        }
    });
    let input = Arc::clone(&to);
    thread::spawn(move || {
        let _ = input.copy(io::stdin(), OUT);
        let _ = input.send(END, b"");
    });
    let mut misses = 0;
    loop {
        let (kind, content) = match frames.recv_timeout(Duration::from_secs(5)) {
            Ok(frame) => frame,
            Err(mpsc::RecvTimeoutError::Timeout) if misses < 3 => {
                misses += 1;
                let _ = to.send(PING, b"");
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => fail("Timeout, server not responding."),
            Err(_) => fail("Connection closed by remote host."),
        };
        misses = 0;
        let written = match kind {
            OUT => io::stdout()
                .write_all(&content)
                .and_then(|()| io::stdout().flush()),
            ERROR => io::stderr().write_all(&content),
            CONFIRMED if is_verbose => {
                eprintln!("debug2: channel 0: open confirm rwindow 2097152 rmax 32768");
                Ok(())
            }
            REFUSED => {
                let reason = String::from_utf8_lossy(&content);
                let start = if is_verbose { "debug2: " } else { "" };
                eprintln!("{start}channel 0: open failed: {reason}");
                fail("stdio forwarding failed");
            }
            END if is_forward => {
                close_output();
                Ok(())
            }
            EXIT => exit(i32::from_le_bytes(content.try_into().unwrap())),
            _ => Ok(()),
        };
        if written.is_err() {
            exit(255);
        }
    }
}

fn port_of(root: &std::path::Path, host: &str) -> u16 {
    let ports = fs::read_to_string(root.join("ports")).unwrap();
    let mut lines = ports.lines().filter_map(|line| line.split_once(' '));
    match lines.find(|(name, _)| *name == host) {
        Some((_, port)) => port.parse().unwrap(),
        None => fail(&format!(
            "ssh: Could not resolve hostname {host}: Name or service not known"
        )),
    }
}

fn fail(reason: &str) -> ! {
    eprintln!("{reason}");
    exit(255)
}

#[cfg(unix)]
fn close_output() {
    unsafe { libc::close(1) };
}

#[cfg(windows)]
fn close_output() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE, SetStdHandle};

    unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        SetStdHandle(STD_OUTPUT_HANDLE, std::ptr::null_mut());
        CloseHandle(output);
    }
}

#[cfg(windows)]
fn shell_of_git() -> i32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCommandLineW() -> *const u16;
    }
    let line = unsafe {
        let start = GetCommandLineW();
        let length = (0..).take_while(|at| *start.add(*at) != 0).count();
        String::from_utf16(std::slice::from_raw_parts(start, length)).unwrap()
    };
    let text = line.split_once("/C \"").unwrap().1;
    let text = text.strip_suffix('"').unwrap();
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            "text=$SHELL_TEXT; unset SHELL_TEXT; eval \"$text\"",
            "sh",
        ])
        .env("SHELL_TEXT", text)
        .status();
    status.unwrap().code().unwrap()
}
