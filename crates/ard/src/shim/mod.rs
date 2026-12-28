mod basic;
pub mod fallback;
pub mod grep;
pub mod install;
mod sed;
pub mod stdout_id;

#[cfg(unix)]
#[path = "unix.rs"]
pub mod sys;
#[cfg(windows)]
#[path = "windows.rs"]
pub mod sys;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{Config, OnInvalid, Overrides};
use crate::model::{Error, ErrorCode};
use crate::reader::{self, Selection};

pub const COMMANDS: [&str; 5] = ["cat", "grep", "head", "sed", "tail"];

const MAX_SEEKABLE_BYTES: u64 = 256 * 1024 * 1024;

pub fn invoked_as(arg0: &OsStr) -> Option<&'static str> {
    let name = Path::new(arg0).file_name()?.to_str()?;
    #[cfg(windows)]
    let name = &name.to_ascii_lowercase();
    #[cfg(windows)]
    let name = name.strip_suffix(".exe").unwrap_or(name);
    COMMANDS.into_iter().find(|command| *command == name)
}

pub struct Call {
    pub name: &'static str,
    pub args: Vec<OsString>,
    pub paths: Vec<OsString>,
}

impl Call {
    pub fn new(name: &'static str, args: Vec<OsString>) -> Self {
        let paths = args.clone();
        Self { name, args, paths }
    }
}

#[derive(Debug)]
pub enum Decision {
    HandOver,
    Print(String),
    Refuse(Error),
    LimitGrep(grep::Handling, Config),
}

struct Request {
    file: usize,
    selection: Selection,
}

pub fn decide(call: &Call) -> Decision {
    let env = |name: &str| std::env::var_os(name);
    let overrides = Overrides {
        raw: true,
        ..Overrides::default()
    };
    let Ok(config) = Config::resolve(&overrides, OnInvalid::UseDefault, env) else {
        return Decision::HandOver;
    };
    if config.passthrough || !stdout_id::is_entry_stdout() {
        return Decision::HandOver;
    }
    if call.name == "grep" {
        return match grep::handling(call) {
            Some(handling) => Decision::LimitGrep(handling, config),
            None => Decision::HandOver,
        };
    }
    let request = match call.name {
        "sed" => sed::request(&call.args),
        name => basic::request(name, &call.args),
    };
    match request {
        Some(request) => answer(call, &request, &config),
        None => Decision::HandOver,
    }
}

fn answer(call: &Call, request: &Request, config: &Config) -> Decision {
    let path = Path::new(&call.paths[request.file]);
    if !can_be_read_here(call.name, path) {
        return Decision::HandOver;
    }
    let Some(for_hints) = absolute(path) else {
        return Decision::HandOver;
    };
    match reader::read(path, request.selection, config) {
        Ok(reading) => Decision::Print(reading.to_text(&for_hints, &Overrides::default())),
        Err(error) if error.code == ErrorCode::Binary => Decision::Refuse(error),
        Err(_) => Decision::HandOver,
    }
}

fn can_be_read_here(command: &str, path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    let seeks = matches!(command, "head" | "tail");
    metadata.is_file()
        && metadata.len() > 0
        && !(seeks && metadata.len() > MAX_SEEKABLE_BYTES)
        && sys::file_identity(path) != stdout_id::of_stdout()
}

fn absolute(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    if cfg!(windows) {
        return Some(path.to_str()?.replace('\\', "/").into());
    }
    Some(path)
}

fn number(arg: &str) -> Option<usize> {
    if !arg.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    arg.parse().ok().filter(|number| *number > 0)
}

fn is_file_operand(arg: &OsStr) -> bool {
    !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shim_is_recognized_by_its_file_name() {
        for (arg0, expected) in [
            ("cat", Some("cat")),
            ("/opt/shims/grep", Some("grep")),
            ("./sed", Some("sed")),
            ("ard", None),
            ("cat2", None),
            ("", None),
            ("/", None),
        ] {
            assert_eq!(invoked_as(OsStr::new(arg0)), expected, "{arg0}");
        }
        #[cfg(windows)]
        assert_eq!(invoked_as(OsStr::new(r"C:\x\CAT.EXE")), Some("cat"));
    }
}
