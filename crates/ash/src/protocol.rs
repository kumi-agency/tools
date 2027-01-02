use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::background::Ready;
use crate::capture::Mode;
use crate::cmdline::Script;
use crate::config::Overrides;
use crate::process::{self, FileId, Identity};
use crate::targets::Place;
use crate::text::Text;
use crate::verdict::Mismatch;

const MAX_FRAME: u32 = 64 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Start(Start),
    Detach { names: Vec<String> },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Started { group: Identity },
    Detached { jobs: Vec<State> },
    Done { outcomes: Vec<Outcome> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub jobs: Vec<Job>,
    pub folder: Option<FileId>,
    pub is_locked: bool,
    pub concurrency: usize,
    pub fail_fast: bool,
    #[serde(default)]
    pub is_alone: bool,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub run: u64,
    pub call: u64,
    pub name: Option<String>,
    pub place: Place,
    pub script: Script,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub options: Overrides,
    pub timeout_ms: Option<u64>,
    pub capture: Mode,
    pub takes_stdin: bool,
    pub log: Text,
    pub record: Text,
    pub log_limit: LogLimit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<Ready>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inherited: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Text>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLimit {
    End(u64),
    Rotate(u64),
}

impl LogLimit {
    pub fn bytes(self) -> u64 {
        match self {
            Self::End(bytes) | Self::Rotate(bytes) => bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Running,
    Ended(Outcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Exited,
    Timeout,
    Signaled,
    SpawnError,
    Interrupted,
    Stopped,
    Cancelled,
    OutputLimit,
    Lost,
    Running,
    Queued,
    Detached,
}

impl Status {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Running | Self::Queued | Self::Detached)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub status: Status,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masked_failures: Vec<Masked>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Left>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<Mismatch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub group: u32,
    pub supervisor: Identity,
    pub members: Vec<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<Detached>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Detached {
    pub mark: String,
    pub name: String,
}

impl Left {
    pub fn now(&self) -> Self {
        let members = process::to_end(self.group).into_iter();
        let is_own = |member: &Identity| {
            self.members.contains(member)
                || match &self.detached {
                    Some(detached) => process::has_mark(member.pid, &detached.mark),
                    None => process::is_from(*member, self.group, self.supervisor),
                }
        };
        Self {
            members: members.filter(is_own).collect(),
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Masked {
    pub command: String,
    pub exit_code: i32,
}

impl Outcome {
    pub fn new(status: Status, exit_code: Option<i32>) -> Self {
        Self {
            status,
            exit_code,
            signal: None,
            duration_ms: 0,
            masked_failures: Vec::new(),
            notes: Vec::new(),
            left: Vec::new(),
            mismatch: None,
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == Status::Exited && self.code() == Some(0)
    }

    pub fn code(&self) -> Option<i32> {
        let hides_failure = self.mismatch.as_ref().is_some_and(|found| found.has_failed);
        match self.exit_code {
            Some(0) if hides_failure => Some(1),
            code => code,
        }
    }
}

pub fn encode(frame: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, frame)?;
    let length = u32::try_from(bytes.len() - 4).ok();
    let length = length.filter(|length| *length <= MAX_FRAME);
    let length = length.ok_or_else(|| io::Error::other("the frame is too long"))?;
    bytes[..4].copy_from_slice(&length.to_le_bytes());
    Ok(bytes)
}

pub fn send(to: &mut impl Write, frame: &impl Serialize) -> io::Result<()> {
    to.write_all(&encode(frame)?)?;
    to.flush()
}

pub fn receive<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<Option<T>> {
    let mut length = [0; 4];
    let mut filled = 0;
    while filled < length.len() {
        match from.read(&mut length[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let length = u32::from_le_bytes(length);
    if length > MAX_FRAME {
        return Err(io::Error::other("the frame is too long"));
    }
    let mut bytes = vec![0; length as usize];
    from.read_exact(&mut bytes)?;
    Ok(Some(serde_json::from_slice(&bytes)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_each_other() {
        let mut bytes = Vec::new();
        let detach = || Request::Detach {
            names: vec!["x".to_owned()],
        };
        send(&mut bytes, &detach()).unwrap();
        send(&mut bytes, &Request::Cancel).unwrap();
        let mut from = &bytes[..];
        assert_eq!(receive(&mut from).unwrap(), Some(detach()));
        assert_eq!(receive(&mut from).unwrap(), Some(Request::Cancel));
        assert_eq!(receive::<Request>(&mut from).unwrap(), None);
        for length in 1..bytes.len() / 2 {
            assert!(
                receive::<Request>(&mut &bytes[..length]).is_err(),
                "{length}"
            );
        }
        assert!(receive::<Request>(&mut &[255; 8][..]).is_err());
    }
}
