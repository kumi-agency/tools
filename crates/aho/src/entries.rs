use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ard::model::{Error, ErrorCode};
use ard::notes::{Evidence, Run};
use ard::private::{check_owner, create_folder, hide_folder, open, replace, state_folder};
use ard::reader::on_one_line;
use serde::{Deserialize, Serialize};

pub const MAX_TEXT: usize = 2000;
const MAX_ALL: usize = 4000;
const MAX_DONE: usize = 20;
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rule,
    Next,
    Decision,
    Failed,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Rule, Self::Next, Self::Decision, Self::Failed];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Next => "next",
            Self::Decision => "decision",
            Self::Failed => "failed",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    pub text: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub done_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Evidence::is_empty")]
    pub evidence: Evidence,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub doubt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Handover {
    schema: u32,
    session: String,
    next: u64,
    pub written_at_ms: u64,
    workspace: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub kind: Option<Kind>,
    pub text: String,
    pub replace: Option<u64>,
    pub run: Option<Run>,
}

fn usage(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Usage, message)
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as u64)
}

impl Handover {
    pub fn open(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.done_at_ms.is_none())
    }

    fn is_expired(&self) -> bool {
        now_ms().saturating_sub(self.written_at_ms) > KEPT.as_millis() as u64
    }

    fn position(&self, id: u64) -> Result<usize, Error> {
        let found = self.entries.iter().position(|entry| entry.id == id);
        found.ok_or_else(|| {
            let message = format!(
                "session {} has no entry {id}; 'aho' shows all",
                self.session
            );
            Error::new(ErrorCode::NotFound, message)
        })
    }

    pub fn find(&self, id: u64) -> Result<&Entry, Error> {
        self.position(id).map(|index| &self.entries[index])
    }

    pub fn add(&mut self, draft: &Draft) -> Result<Entry, Error> {
        let text = draft.text.trim();
        let length = text.chars().count();
        if length == 0 {
            return Err(usage("the text is empty"));
        }
        if length > MAX_TEXT {
            return Err(usage(format!(
                "the text has {length} characters, and an entry takes {MAX_TEXT}; make it \
                 shorter, or two entries of it"
            )));
        }
        let now = now_ms();
        let evidence = Evidence {
            edit: None,
            run: draft.run.clone(),
        };
        let entry = match (draft.replace, draft.kind) {
            (Some(id), kind) => {
                let index = self.position(id)?;
                let entry = &mut self.entries[index];
                entry.kind = kind.unwrap_or(entry.kind);
                text.clone_into(&mut entry.text);
                entry.updated_at_ms = now;
                entry.done_at_ms = None;
                entry.evidence = evidence;
                entry.clone()
            }
            (None, Some(kind)) => {
                let entry = Entry {
                    id: self.next,
                    kind,
                    text: text.to_owned(),
                    created_at_ms: now,
                    updated_at_ms: now,
                    done_at_ms: None,
                    evidence,
                    doubt: None,
                };
                self.next += 1;
                self.entries.push(entry.clone());
                entry
            }
            (None, None) => return Err(usage("the entry has no kind")),
        };
        self.written_at_ms = now;
        Ok(entry)
    }

    pub fn check_length(&self) -> Result<(), Error> {
        let all: usize = self.open().map(|entry| entry.text.chars().count()).sum();
        match all > MAX_ALL {
            true => Err(usage(format!(
                "all entries together would have {all} characters, and at most {MAX_ALL} are \
                 kept; first take out what no longer counts, with 'aho done ID' or 'aho rm ID'"
            ))),
            false => Ok(()),
        }
    }

    pub fn finish(&mut self, id: u64) -> Result<Entry, Error> {
        let index = self.position(id)?;
        let entry = &mut self.entries[index];
        if entry.kind != Kind::Next {
            return Err(usage(format!(
                "{id} is a '{}', and only a 'next' can be done; to take it out: aho rm {id}",
                entry.kind.name()
            )));
        }
        self.written_at_ms = now_ms();
        entry.done_at_ms = entry.done_at_ms.or(Some(self.written_at_ms));
        Ok(entry.clone())
    }

    pub fn remove(&mut self, id: u64) -> Result<(), Error> {
        let index = self.position(id)?;
        self.entries.remove(index);
        self.written_at_ms = now_ms();
        Ok(())
    }

    fn forget_old(&mut self) {
        let mut done: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter_map(|entry| Some((entry.done_at_ms?, entry.id)))
            .collect();
        done.sort_unstable();
        let old = done.len().saturating_sub(MAX_DONE);
        let old = &done[..old];
        self.entries
            .retain(|entry| !old.iter().any(|(_, id)| *id == entry.id));
    }
}

pub struct Store {
    state: PathBuf,
    folder: PathBuf,
}

pub struct Locked<'a> {
    store: &'a Store,
    _lock: File,
}

impl Store {
    pub fn open() -> Result<Self, Error> {
        let state = state_folder("aho")?;
        Ok(Self {
            folder: state.join("sessions"),
            state,
        })
    }

    fn failed(&self, error: &io::Error) -> Error {
        let folder = self.folder.display();
        let message = format!(
            "cannot use '{folder}', where entries are: {error}; AHO_STATE_DIR can name another \
             folder for them"
        );
        Error::new(ErrorCode::Io, message)
    }

    fn file(&self, session: &str) -> PathBuf {
        self.folder.join(format!("{session}.json"))
    }

    pub fn read(&self, session: &str) -> Result<Option<Handover>, Error> {
        match check_owner(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result.map_err(|error| self.failed(&error))?,
        }
        let found = load(&self.file(session))?;
        if let Some(other) = found.as_ref().filter(|found| found.session != session) {
            return Err(usage(format!(
                "session '{session}' has the file of session '{}'; take a name that differs in \
                 more than upper and lower case",
                other.session
            )));
        }
        Ok(found.filter(|found| !found.is_expired()))
    }

    pub fn latest_of(&self, workspace: &Path, except: &str) -> Option<(String, u64)> {
        let workspace = workspace.to_string_lossy();
        check_owner(&self.folder).ok()?;
        let files = fs::read_dir(&self.folder).ok()?.flatten();
        let files = files.map(|entry| entry.path()).filter(|path| is_one(path));
        let all = files.filter_map(|path| load(&path).ok().flatten());
        let others = all.filter(|one| {
            one.session != except
                && one.workspace == workspace
                && !one.is_expired()
                && one.open().next().is_some()
        });
        let latest = others.max_by_key(|one| one.written_at_ms)?;
        Some((latest.session, latest.written_at_ms))
    }

    pub fn lock(&self) -> Result<Locked<'_>, Error> {
        let lock = || {
            if let Some(above) = self.state.parent() {
                fs::create_dir_all(above)?;
            }
            for folder in [&self.state, &self.folder] {
                create_folder(folder)?;
                hide_folder(folder)?;
            }
            let lock = open(
                &self.folder.join("lock"),
                File::options().read(true).append(true),
            )?;
            lock.lock()?;
            Ok(lock)
        };
        let lock = lock().map_err(|error: io::Error| self.failed(&error))?;
        Ok(Locked {
            store: self,
            _lock: lock,
        })
    }
}

impl Locked<'_> {
    pub fn read(&self, session: &str) -> Result<Handover, Error> {
        let found = self.store.read(session)?;
        Ok(found.unwrap_or_else(|| Handover {
            schema: FORMAT,
            session: session.to_owned(),
            next: 1,
            written_at_ms: 0,
            workspace: String::new(),
            entries: Vec::new(),
        }))
    }

    pub fn write(&self, mut handover: Handover, workspace: &Path) -> Result<(), Error> {
        handover.forget_old();
        handover.workspace = workspace.to_string_lossy().into_owned();
        let path = self.store.file(&handover.session);
        let write = || {
            let bytes = serde_json::to_vec(&handover)?;
            replace(&path, &self.store.folder.join("new"), &bytes)
        };
        write().map_err(|error: io::Error| self.store.failed(&error))?;
        self.sweep();
        Ok(())
    }

    fn sweep(&self) {
        let files = fs::read_dir(&self.store.folder).into_iter().flatten();
        for entry in files.flatten() {
            let written = entry.metadata().and_then(|metadata| metadata.modified());
            let age = written.ok().and_then(|written| written.elapsed().ok());
            let path = entry.path();
            if is_one(&path) && age.is_some_and(|age| age > KEPT) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn is_one(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("json"))
}

fn load(path: &Path) -> Result<Option<Handover>, Error> {
    #[derive(Deserialize)]
    struct Part {
        schema: u32,
    }
    let failed = |error: &dyn std::fmt::Display| {
        let message = format!("cannot read '{}': {error}", path.display());
        Error::new(ErrorCode::Io, message)
    };
    let bytes = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes.map_err(|error| failed(&error))?,
    };
    if serde_json::from_slice(&bytes).is_ok_and(|part: Part| part.schema > FORMAT) {
        return Err(failed(&"it is from a newer version of aho"));
    }
    let found = serde_json::from_slice(&bytes);
    found.map(Some).map_err(|error| failed(&error))
}

pub fn shown(text: &str, indent: &str) -> String {
    let lines: Vec<String> = text.lines().map(on_one_line).collect();
    lines.join(&format!("\n{indent}"))
}
