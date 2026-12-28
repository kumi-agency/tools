use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

pub fn spawn(command: &mut Command) -> io::Result<Child> {
    command.current_dir("/").process_group(0).spawn()
}

pub fn stay() -> io::Result<()> {
    unsafe { libc::setsid() };
    Ok(())
}

pub fn end(pid: i32, is_late: bool) {
    let signal = match is_late {
        true => libc::SIGKILL,
        false => libc::SIGTERM,
    };
    unsafe { libc::kill(-pid, signal) };
}

pub fn close_output() -> io::Result<()> {
    let nothing = File::options().write(true).open("/dev/null")?;
    match unsafe { libc::dup2(nothing.as_raw_fd(), libc::STDOUT_FILENO) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}
