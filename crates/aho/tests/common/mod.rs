#![allow(dead_code, reason = "no test file uses all of it")]

#[path = "../../../ard/tests/common/repo.rs"]
pub mod repo;
pub mod work;

use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

pub fn aho(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aho"));
    command.args(args);
    isolate(&mut command);
    command
}

pub fn isolate(command: &mut Command) {
    command.stdin(Stdio::null());
    for name in [
        "ARD_MAX_CHARS",
        "ARD_MAX_LINE_LEN",
        "ASH_MAX_CHARS",
        "ASH_SESSION",
        "ASH_SESSION_TTL",
        "ASH_RUN",
        "CLAUDE_CODE_SESSION_ID",
        "XDG_STATE_HOME",
    ] {
        command.env_remove(name);
    }
    let state = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("state");
    command.env("ARD_STATE_DIR", state.join("ard"));
    command.env("AHO_STATE_DIR", state.join("aho"));
}

pub fn finish(mut command: Command, input: &str) -> Output {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

pub fn printed(output: &Output, args: &[&str]) -> String {
    assert_eq!(text(&output.stderr), "", "{args:?}");
    assert_eq!(output.status.code(), Some(0), "{args:?}");
    text(&output.stdout).to_owned()
}

pub fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

pub fn json_error(output: &Output, code: &str) -> Value {
    assert_eq!(text(&output.stderr), "");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected = match code {
        "not_found" => 1,
        "ambiguous" => 3,
        _ => 2,
    };
    assert_eq!(output.status.code(), Some(expected), "{json}");
    assert_eq!((&json["schema"], &json["ok"]), (&1.into(), &false.into()));
    assert_eq!(json["error"]["code"], code, "{json}");
    json
}

pub fn directory(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

pub fn real(path: impl AsRef<Path>) -> PathBuf {
    let real = path.as_ref().canonicalize().unwrap();
    match real.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(plain) if cfg!(windows) => plain.into(),
        _ => real,
    }
}
