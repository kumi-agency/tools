use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, IsTerminal, PipeReader};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::stdout_id::Identity;

static CLOSED_STREAMS: AtomicU8 = AtomicU8::new(0);
static SIGPIPE_WAS_IGNORED: AtomicBool = AtomicBool::new(false);

pub extern "C" fn note_startup_state() {
    for fd in 0..3 {
        if unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1 {
            CLOSED_STREAMS.fetch_or(1 << fd, Ordering::Relaxed);
        }
    }
    let ignored = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut action) == 0
            && action.sa_sigaction == libc::SIG_IGN
    };
    SIGPIPE_WAS_IGNORED.store(ignored, Ordering::Relaxed);
}

fn was_closed(stream: i32) -> bool {
    CLOSED_STREAMS.load(Ordering::Relaxed) & (1 << stream) != 0
}

fn stream_metadata(stream: i32) -> Option<Metadata> {
    if was_closed(stream) {
        return None;
    }
    let file = ManuallyDrop::new(unsafe { File::from_raw_fd(stream) });
    file.metadata().ok()
}

fn identity(metadata: &Metadata) -> Identity {
    Identity {
        volume: metadata.dev(),
        file: metadata.ino().into(),
    }
}

pub fn stream_identity(stream: i32) -> Option<Identity> {
    stream_metadata(stream).as_ref().map(identity)
}

pub fn file_identity(path: &Path) -> Option<Identity> {
    fs::metadata(path).ok().as_ref().map(identity)
}

pub fn stdout_is_a_file() -> bool {
    stream_metadata(1).is_some_and(|metadata| metadata.is_file())
}

pub fn stdout_is_deleted() -> bool {
    stream_metadata(1).is_some_and(|metadata| metadata.nlink() == 0)
}

pub fn stdout_is_a_terminal() -> bool {
    io::stdout().is_terminal()
}

pub fn stdout_path() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    return fs::read_link("/proc/self/fd/1").ok();
    #[cfg(target_os = "macos")]
    {
        let mut buffer = vec![0u8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(1, libc::F_GETPATH, buffer.as_mut_ptr()) } == -1 {
            return None;
        }
        buffer.truncate(buffer.iter().position(|byte| *byte == 0)?);
        return Some(OsStr::from_bytes(&buffer).into());
    }
    #[allow(unreachable_code)]
    None
}

pub fn is_running(process: u32) -> bool {
    let Ok(process) = i32::try_from(process) else {
        return false;
    };
    let found = unsafe { libc::kill(process, 0) } == 0;
    found || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

pub fn was_replaced_by_this(process: u32) -> bool {
    process == std::process::id()
}

pub fn is_parent(process: u32) -> bool {
    process == std::os::unix::process::parent_id()
}

pub fn is_runnable(path: &Path) -> bool {
    let is_file = fs::metadata(path).is_ok_and(|metadata| metadata.is_file());
    let Ok(path) = c_string(path.as_os_str()) else {
        return false;
    };
    is_file && unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0
}

pub fn file_name(command: &str) -> OsString {
    command.into()
}

pub fn other_locations(_command: &str) -> Vec<PathBuf> {
    Vec::new()
}

pub fn link_program(program: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(program, link)
}

fn c_string(text: &OsStr) -> io::Result<CString> {
    Ok(CString::new(text.as_bytes())?)
}

pub fn hand_over(program: &Path, args: &[OsString]) -> io::Error {
    match try_hand_over(program, args) {
        Ok(never) => match never {},
        Err(error) => error,
    }
}

pub fn hand_over_by_name(command: &[OsString]) -> io::Error {
    let name = Path::new(&command[0]);
    if command[0].as_bytes().contains(&b'/') {
        return hand_over(name, command);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path).map(|directory| directory.join(name));
    match found.into_iter().find(|program| is_runnable(program)) {
        Some(program) => hand_over(&program, command),
        None => io::ErrorKind::NotFound.into(),
    }
}

fn try_hand_over(program: &Path, args: &[OsString]) -> io::Result<std::convert::Infallible> {
    let program = c_string(program.as_os_str())?;
    let args: Vec<CString> = args
        .iter()
        .map(|arg| c_string(arg))
        .collect::<Result<_, _>>()?;
    let execute = |program: &CString, args: &[&CString]| {
        let mut pointers: Vec<_> = args.iter().map(|arg| arg.as_ptr()).collect();
        pointers.push(std::ptr::null());
        unsafe { libc::execv(program.as_ptr(), pointers.as_ptr()) };
        io::Error::last_os_error()
    };
    for stream in (0..3).filter(|stream| was_closed(*stream)) {
        unsafe { libc::close(stream) };
    }
    if !SIGPIPE_WAS_IGNORED.load(Ordering::Relaxed) {
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    let mut error = execute(&program, &args.iter().collect::<Vec<_>>());
    if error.raw_os_error() == Some(libc::ENOEXEC) {
        let shell = c"/bin/sh".to_owned();
        let args: Vec<_> = [&shell, &program].into_iter().chain(&args[1..]).collect();
        error = execute(&shell, &args);
    }
    Err(error)
}

pub struct Running(Child);

pub fn start(
    program: &Path,
    args: &[OsString],
    with_stderr: bool,
) -> io::Result<(Running, PipeReader)> {
    let (reader, writer) = io::pipe()?;
    let mut command = Command::new(program);
    command.arg0(&args[0]).args(&args[1..]);
    if with_stderr {
        command.stderr(writer.try_clone()?);
    }
    let child = command.stdout(writer).spawn()?;
    Ok((Running(child), reader))
}

impl Running {
    pub fn stop(&mut self) {
        let _ = self.0.kill();
    }

    pub fn wait(&mut self) -> io::Result<i32> {
        let status = self.0.wait()?;
        let by_signal = || status.signal().map(|signal| 128 + signal);
        Ok(status.code().or_else(by_signal).unwrap_or(1))
    }
}
