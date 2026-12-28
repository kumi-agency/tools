use std::fmt;

use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

pub use ash::model::exit;

pub const VERSION: &str = env!("ARC_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Usage,
    UnsupportedSyntax,
    Config,
    Node,
    Unreachable,
    Login,
    Platform,
    Deploy,
    Protocol,
    Survival,
    Directory,
    EnvFile,
    NotFound,
    Running,
    Port,
    Forward,
    Owner,
    Conflict,
    Path,
    Changed,
    State,
    Io,
}

pub const UPDATE: &str = concat!(
    "\nthis is arc ",
    env!("ARC_VERSION"),
    "; update it on the machine where you call it"
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl From<ash::model::Error> for Error {
    fn from(error: ash::model::Error) -> Self {
        use ash::model::ErrorCode as Code;

        let code = match error.code {
            Code::Usage => ErrorCode::Usage,
            Code::UnsupportedSyntax => ErrorCode::UnsupportedSyntax,
            Code::Directory => ErrorCode::Directory,
            Code::EnvFile => ErrorCode::EnvFile,
            Code::NotFound => ErrorCode::NotFound,
            Code::Running => ErrorCode::Running,
            Code::Port => ErrorCode::Port,
            Code::Session => ErrorCode::State,
            _ => ErrorCode::Io,
        };
        let mut message = error.message;
        if code == ErrorCode::State && message.contains("a newer version") {
            message += UPDATE;
        }
        Self::new(code, message)
    }
}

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

pub fn printable(text: &str) -> String {
    let is_allowed = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    text.chars().filter(is_allowed).collect()
}

pub fn printable_name(name: &str) -> String {
    let sign = |c: char| if c.is_control() { '\u{fffd}' } else { c };
    name.chars().map(sign).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_elsewhere_controls_nothing() {
        assert_eq!(printable("a\x1b[2J\tb\r\n"), "a[2J\tb\n");
        assert_eq!(printable_name("a\nb\x1b"), "a\u{fffd}b\u{fffd}");
    }
}
