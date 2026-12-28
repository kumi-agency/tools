use std::fmt;

use serde::Serialize;

pub const SCHEMA_VERSION: u32 = 1;

pub mod exit {
    pub const RUNNING: i32 = 75;
    pub const TIMEOUT: i32 = 124;
    pub const FAILURE: i32 = 125;
    pub const NOT_EXECUTABLE: i32 = 126;
    pub const NOT_FOUND: i32 = 127;
    pub const STOPPED: i32 = SIGNAL_BASE + 15;
    pub const SIGNAL_BASE: i32 = 128;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Usage,
    UnsupportedSyntax,
    Directory,
    Session,
    Expired,
    Slot,
    EnvFile,
    NotFound,
    Running,
    Port,
    NotReady,
    Io,
    Edit,
    Tool,
    ScriptSyntax,
    ScriptException,
    ScriptResult,
    ScriptMemory,
    ScriptTimeout,
}

impl ErrorCode {
    pub fn name(self) -> String {
        let name = serde_json::to_value(self).expect("a code serializes");
        name.as_str().expect("it is a string").to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Usage, message)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Io, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Serialize)]
pub struct Envelope<T> {
    pub schema: u32,
    pub ok: bool,
    pub command: Option<&'static str>,
    pub data: Option<T>,
    pub truncated: bool,
    pub next: Option<Vec<String>>,
    pub error: Option<Error>,
}

impl<T: Serialize> Envelope<T> {
    pub fn new(command: &'static str, ok: bool, data: T) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            ok,
            command: Some(command),
            data: Some(data),
            truncated: false,
            next: None,
            error: None,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("result data serializes to JSON")
    }
}

impl Envelope<()> {
    pub fn failure(command: Option<&'static str>, error: Error) -> Self {
        Self {
            schema: SCHEMA_VERSION,
            ok: false,
            command,
            data: None,
            truncated: false,
            next: None,
            error: Some(error),
        }
    }
}
