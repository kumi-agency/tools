use std::ffi::OsString;
use std::io::{self, PipeReader, Read};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::model::exit;

#[cfg(unix)]
#[path = "unix.rs"]
mod sys;
#[cfg(unix)]
pub use sys::{Copy, copy};
#[cfg(windows)]
#[path = "windows.rs"]
mod sys;
#[cfg(windows)]
pub use sys::{ask_from_console, spawn_apart};

pub use sys::{
    FileId, Group, Output, STOP_ALL, STOP_SIGNALS, STOP_SOME, Waiter, adopt_orphans, boot,
    detach_from_terminal, end_group, end_groups, file_id, folder_id, has_mark, is_from, is_going,
    is_hung_up, is_named_pipe, is_plain_script, is_running, is_same_file, keep_streams_private,
    kill, marked, members, null_device, own_program, own_streams, patiently, pipe, private_file,
    signal, signal_name, stderr_as_stdin, stop_watching, to_end, unnamed_file, was_broken_pipe,
    watch_signals,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub pid: u32,
    pub start_time: u64,
}

impl Identity {
    pub fn of(pid: u32) -> Self {
        let start_time = sys::start_time(pid).unwrap_or(0);
        Self { pid, start_time }
    }

    pub fn own() -> Self {
        Self::of(std::process::id())
    }
}

pub const MARK: &str = "ASH_RUN";

pub const WITNESS: &str = "ASH_STARTED";

#[cfg(windows)]
pub const ASK: &str = "__ask";

pub fn mark_of(folder: FileId, run: u64) -> String {
    let (device, number, created) = folder;
    format!("{device:x}.{number:x}.{created:x}:{run}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    pub process: Identity,
    pub group: u32,
    pub name: String,
    pub mark: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Force {
    Ask,
    Kill,
}

pub struct Launch {
    pub program: PathBuf,
    pub name: OsString,
    pub args: Args,
    pub env: Vec<(String, OsString)>,
    pub dir: PathBuf,
    pub stdin: Stdio,
    pub stdout: Stdio,
    pub stderr: Stdio,
}

pub enum Args {
    List(Vec<OsString>),
    Raw(OsString),
}

pub fn on_first_signal(mut signals: PipeReader, first: impl FnOnce(i32) + Send + 'static) {
    std::thread::spawn(move || {
        let mut signal = [0];
        if signals.read_exact(&mut signal).is_ok() {
            first(i32::from(signal[0]));
        }
        if signals.read_exact(&mut signal).is_ok() {
            std::process::exit(exit::SIGNAL_BASE + i32::from(signal[0]));
        }
    });
}

pub fn spawn(command: &mut std::process::Command) -> io::Result<std::process::Child> {
    let _lock = spawn_lock();
    command.spawn()
}

fn spawn_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}
