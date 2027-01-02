use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

use ash::embed::Status as JobStatus;
use ash::text::Text;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{Error, exit};
use crate::script::{Content, Script};
use crate::sync::{Source, Summary};
use crate::tree::Entry;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Ping,
    Refresh(Refresh),
    Leave(Leave),
    Look { process: String },
    UseScope { on: bool },
    Run(Run),
    Wait(Wait),
    Log(Log),
    Stop(Stop),
    Status(Status),
    Reach { host: String, port: u16 },
    Push(Push),
    Pull(Pull),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Push {
    pub context: Context,
    pub dir: String,
    pub file: Option<String>,
    pub source: Source,
    pub is_forced: bool,
    pub is_dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_place: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pull {
    pub context: Context,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Context {
    pub node: String,
    pub workdir: String,
    pub caller: Caller,
    pub words: Vec<String>,
    pub is_json: bool,
    pub max_chars: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    pub client: String,
    pub host: String,
    pub session: String,
}

impl Caller {
    pub fn is_same(&self, other: &Self) -> bool {
        (&self.client, &self.session) == (&other.client, &other.session)
    }
}

impl fmt::Display for Caller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "session {} on {}", self.session, self.host)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    Program(Vec<Text>),
    Line(String),
    Shell(String),
    Script(Script),
}

impl Form {
    pub fn is_unicode(&self) -> bool {
        let words = match self {
            Self::Program(words) => words,
            Self::Script(script) => &script.args,
            Self::Line(_) | Self::Shell(_) => return true,
        };
        words.iter().all(|word| word.0.to_str().is_some())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub context: Context,
    pub request: String,
    pub name: Option<String>,
    pub dir: Option<String>,
    pub form: Form,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Content>,
    pub env: Variables,
    pub env_files: Vec<String>,
    pub ready: Option<Ready>,
    pub time_limit_ms: Option<u64>,
    pub wait_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<Origin>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allows_failures: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub dir: String,
    pub path: String,
    pub state: String,
    pub push: String,
    pub own_place: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub port: Option<u16>,
    pub http: Option<String>,
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wait {
    pub context: Context,
    pub job: Job,
    pub limit_ms: Option<u64>,
    pub shows_command: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Number(u64),
    Name(String),
    Request(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lines {
    Range(usize, Option<usize>),
    Last(usize),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Log {
    pub context: Context,
    pub job: Job,
    pub lines: Option<Lines>,
    pub is_raw: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub context: Context,
    pub jobs: Vec<Job>,
    pub grace_ms: u64,
    pub is_forced: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub context: Context,
    pub job: Option<Job>,
    pub has_all_sessions: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refresh {
    pub workdir: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leave {
    pub is_scoped: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub workdir: String,
    pub has_workdir: bool,
    pub variables: Vec<String>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Refused(Error),
    Pong,
    Machine(Machine),
    Left { process: String },
    Looked(Looked),
    Done,
    Started { run: u64 },
    Answer(Answer),
    Reached(Result<IpAddr, String>),
    Others(Vec<Text>),
    Wanted(Vec<u32>),
    Pushed(Pushed),
    Found(Found),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pushed {
    pub dir: String,
    pub summary: Summary,
    pub notes: Vec<String>,
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Text>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub is_directory: bool,
    pub has_modes: bool,
    pub notes: Vec<String>,
}

pub const BATCH: usize = 5000;

pub fn batches(entries: &[Entry]) -> impl Iterator<Item = &[Entry]> {
    entries.chunks(BATCH).chain(std::iter::once(&[][..]))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub text: String,
    pub notes: Vec<String>,
    pub exit: i32,
    pub status: Option<JobStatus>,
    pub data: Value,
    pub is_truncated: bool,
    pub next: Option<Vec<String>>,
}

impl Answer {
    pub fn is_open(&self) -> bool {
        self.exit == exit::RUNNING && self.status.is_some_and(JobStatus::is_open)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    pub is_alive: bool,
    pub lingers: Option<bool>,
    pub user: String,
}

pub type Variables = BTreeMap<String, String>;
