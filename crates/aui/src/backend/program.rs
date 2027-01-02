use std::env;
use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::failure::{Code, Failure};

const POLL: Duration = Duration::from_millis(5);
const REST: Duration = Duration::from_millis(500);

pub struct Program {
    pub name: &'static str,
    pub variable: &'static str,
    pub tested: &'static str,
    pub install: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct State {
    pub version: String,
    pub is_tested: bool,
    pub access: Vec<(String, String)>,
}

pub struct Answer {
    pub code: Option<i32>,
    pub out: String,
    pub error: String,
}

impl Answer {
    pub fn json(&self) -> Option<Value> {
        let mut lines = self.out.lines().rev();
        let line = lines.find(|line| line.trim_start().starts_with('{'))?;
        serde_json::from_str(line).ok()
    }

    pub fn first_words(&self) -> String {
        let text = match self.error.trim() {
            "" => self.out.trim(),
            error => error,
        };
        text.chars().take(400).collect()
    }
}

pub struct Call<'a> {
    pub args: Vec<String>,
    pub input: Option<&'a str>,
    pub limit: Duration,
    pub acts: bool,
    pub environment: Vec<(&'static str, Option<OsString>)>,
}

impl Call<'_> {
    pub fn new<'a>(args: &[&str]) -> Call<'a> {
        Call {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            input: None,
            limit: Duration::from_secs(45),
            acts: false,
            environment: Vec::new(),
        }
    }
}

impl Program {
    fn path(&self) -> OsString {
        let given = env::var_os(self.variable).filter(|path| !path.is_empty());
        given.unwrap_or_else(|| self.name.into())
    }

    pub fn is_tested(&self, version: &str) -> bool {
        let minor = |version: &str| {
            let mut parts = version.split('.');
            (
                parts.next().map(str::to_owned),
                parts.next().map(str::to_owned),
            )
        };
        minor(version) == minor(self.tested)
    }

    pub fn ask(&self, call: &Call) -> Result<Answer, Failure> {
        let mut command = Command::new(self.path());
        command.args(&call.args);
        for (name, value) in &call.environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command.stdin(match call.input {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        });
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| match error.kind() {
            ErrorKind::NotFound => {
                let message = format!("{} is not installed", self.name);
                Failure::new(Code::Unavailable, message).next(self.install)
            }
            _ => Failure::new(
                Code::Unavailable,
                format!("cannot start {}: {error}", self.name),
            ),
        })?;
        if let (Some(text), Some(mut input)) = (call.input, child.stdin.take()) {
            let text = text.to_owned();
            thread::spawn(move || input.write_all(text.as_bytes()));
        }
        let out = collect(child.stdout.take());
        let error = collect(child.stderr.take());
        let Some(code) = wait(&mut child, call.limit) else {
            let _ = child.kill();
            let _ = child.wait();
            let seconds = call.limit.as_secs();
            let message = format!("{} did not answer within {seconds}s", self.name);
            return Err(match call.acts {
                true => Failure::new(Code::Timeout, message).next("aui view"),
                false => Failure::new(Code::Unavailable, message),
            });
        };
        Ok(Answer {
            code,
            out: taken(&out),
            error: taken(&error),
        })
    }
}

fn wait(child: &mut Child, limit: Duration) -> Option<Option<i32>> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code()),
            Ok(None) if start.elapsed() < limit => thread::sleep(POLL),
            Ok(None) | Err(_) => return None,
        }
    }
}

fn collect(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = channel();
    if let Some(mut pipe) = pipe {
        thread::spawn(move || {
            let mut buffer = vec![0; 64 * 1024];
            while let Ok(count @ 1..) = pipe.read(&mut buffer) {
                if sender.send(buffer[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    receiver
}

fn taken(receiver: &Receiver<Vec<u8>>) -> String {
    let mut bytes = Vec::new();
    while let Ok(more) = receiver.recv_timeout(REST) {
        bytes.extend(more);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
