use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::process::{self, Identity};
use crate::protocol::{Job, Left, Outcome, Status};
use crate::session::{now_ms, replace};

pub const FORMAT: u32 = 1;

pub fn is_newer(json: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Part {
        schema: u32,
    }
    serde_json::from_slice(json).is_ok_and(|part: Part| part.schema > FORMAT)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    schema: u32,
    pub job: Job,
    pub started_at: u64,
    pub supervisor: Identity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boot: Option<String>,
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Identity>,
}

impl Record {
    pub fn new(job: &Job) -> Self {
        Self {
            schema: FORMAT,
            job: job.clone(),
            started_at: now_ms(),
            supervisor: Identity::own(),
            boot: process::boot().map(str::to_owned),
            outcome: Outcome::new(Status::Queued, None),
            groups: Vec::new(),
        }
    }

    pub fn load(path: &Path) -> Option<Self> {
        let read = || -> Option<Self> {
            let record: Self =
                serde_json::from_slice(&process::patiently(|| fs::read(path)).ok()?).ok()?;
            (record.schema <= FORMAT).then(|| record.without_strangers())
        };
        let is_open = |record: &Self| record.outcome.status.is_open();
        let record = read()?;
        if !is_open(&record) || process::is_running(record.supervisor) {
            return Some(record);
        }
        let mut record = read()?;
        if is_open(&record) {
            record.outcome.status = Status::Lost;
        }
        Some(record)
    }

    fn without_strangers(mut self) -> Self {
        if self.boot.is_some() && self.boot.as_deref() != process::boot() {
            self.supervisor.start_time = 0;
            self.groups.clear();
            self.outcome.left.clear();
        }
        self
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        replace(path, &serde_json::to_vec(self)?)
    }

    pub fn now(&self) -> Outcome {
        let mut outcome = self.outcome.clone();
        if outcome.status == Status::Running {
            outcome.duration_ms = now_ms().saturating_sub(self.started_at);
        }
        outcome
    }

    pub fn is_open(&self) -> bool {
        self.outcome.status.is_open()
    }

    pub fn pid(&self) -> Option<u32> {
        let leader = self.groups.last().filter(|_| self.is_open());
        leader.map(|leader| leader.pid)
    }

    pub fn has_failed(&self) -> bool {
        let status = self.outcome.status;
        let was_ended = matches!(status, Status::Stopped | Status::Cancelled);
        !self.outcome.is_ok() && !self.is_open() && !was_ended
    }

    pub fn title(&self) -> String {
        let Job {
            run, name, place, ..
        } = &self.job;
        match name {
            Some(name) => format!("{name} #{run}"),
            None => format!("#{run} {}", place.label),
        }
    }

    pub fn left(&self) -> Vec<Left> {
        let mut left = self.outcome.left.clone();
        if self.outcome.status == Status::Lost {
            left.extend(self.groups.iter().map(|leader| Left {
                group: leader.pid,
                supervisor: self.supervisor,
                members: vec![*leader],
                detached: None,
            }));
        }
        let left = left.iter().map(Left::now);
        left.filter(|left| !left.members.is_empty()).collect()
    }
}

pub fn stop_file(record: &Path) -> PathBuf {
    record.with_extension("stop")
}
