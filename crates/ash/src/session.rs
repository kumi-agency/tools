use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::cleanup;
use crate::client::Input;
use crate::config::{DEFAULT_SESSION_TTL, session_ttl, variable};
use crate::model::{Error, ErrorCode};
use crate::process::{self, FileId};
use crate::protocol::{Job, Left};
use crate::record::{self, FORMAT, Record};
use crate::targets::{Env, Origin, Place};
use crate::text::{Text, ash};
use crate::voice;

const MAX_ID: usize = 100;
const STATE: &str = "session.json";
pub const LOCK: &str = "lock";
pub(crate) const IDENTITY: &str = "id";
const LOCK_TRIES: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    schema: u32,
    pub session_id: String,
    #[serde(default)]
    current: Option<Position>,
    #[serde(default)]
    previous: Option<Position>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<Choice>,
    #[serde(default)]
    pub slots: BTreeMap<String, Slot>,
    pub next_run: u64,
    #[serde(default)]
    pub first_run: u64,
    #[serde(default)]
    pub jobs: BTreeMap<String, u64>,
    #[serde(default)]
    pub expired: Option<Expired>,
    #[serde(default = "default_ttl_ms")]
    pub ttl_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Words>,
    #[serde(flatten)]
    others: serde_json::Map<String, serde_json::Value>,
    #[serde(skip)]
    caller: Option<Text>,
}

fn default_ttl_ms() -> u64 {
    DEFAULT_SESSION_TTL.as_millis() as u64
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub cwd: Text,
    pub cwd_slot: Option<String>,
    #[serde(default, skip_serializing_if = "Env::is_empty")]
    pub env: Env,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    pub text: String,
    pub written_at_ms: u64,
    pub before_run: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Choice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    caller: Option<Text>,
    current: Position,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Position>,
}

impl Choice {
    fn lose(self) -> Lost {
        Lost {
            caller: self.caller,
            env: self.current.env.names(),
            env_files: self.current.env.paths(),
            cwd: self.current.cwd,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub dir: Text,
    #[serde(default, skip_serializing_if = "Env::is_empty")]
    pub env: Env,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expired {
    pub cwd: Option<Text>,
    pub env: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_files: Vec<String>,
    pub slots: BTreeMap<String, Text>,
    pub stopped: Vec<String>,
    pub ttl_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<Lost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Lost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    caller: Option<Text>,
    cwd: Text,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    env: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    env_files: Vec<String>,
}

fn chosen<'a, T>(
    choices: &'a [T],
    caller: Option<&Text>,
    of: impl Fn(&'a T) -> (Option<&'a Text>, &'a Text),
) -> Option<&'a T> {
    let own = choices.iter().find(|choice| of(choice).0 == caller);
    own.or_else(|| match caller.map(Text::as_path) {
        Some(caller) => choices.iter().find(|choice| {
            let (from, cwd) = of(choice);
            from.is_none() && workspace(cwd.as_path()) == Some(caller)
        }),
        None => choices.last(),
    })
}

impl State {
    fn new(session_id: &str) -> Self {
        Self {
            schema: FORMAT,
            session_id: session_id.to_owned(),
            current: None,
            previous: None,
            choices: Vec::new(),
            slots: BTreeMap::new(),
            next_run: 1,
            first_run: 1,
            jobs: BTreeMap::new(),
            expired: None,
            ttl_ms: default_ttl_ms(),
            words: None,
            others: serde_json::Map::new(),
            caller: None,
        }
    }

    fn choice(&self) -> Option<&Choice> {
        chosen(&self.choices, self.caller.as_ref(), |choice| {
            (choice.caller.as_ref(), &choice.current.cwd)
        })
    }

    fn older(&self) -> Option<&Position> {
        let last = self.choices.last().map(|choice| &choice.current);
        self.current
            .as_ref()
            .filter(|current| last != Some(current))
    }

    fn keep_older(&mut self) {
        let Some(current) = self.older().cloned() else {
            return;
        };
        let caller = workspace(current.cwd.as_path()).map(|dir| Text::from(dir.to_owned()));
        if caller.is_some() && self.choices.iter().all(|choice| choice.caller != caller) {
            self.choices.push(Choice {
                caller,
                current,
                previous: self.previous.clone(),
            });
        }
    }

    pub fn current(&self) -> Option<&Position> {
        let choice = self.choice().map(|choice| &choice.current);
        choice.or_else(|| self.older())
    }

    pub fn previous(&self) -> Option<&Position> {
        match self.choice() {
            Some(choice) => choice.previous.as_ref(),
            None => self.older().and(self.previous.as_ref()),
        }
    }

    pub fn choose(&mut self, position: Position, called_in: Option<PathBuf>) {
        let old = self.current().cloned().or_else(|| {
            Some(Position {
                cwd: called_in?.into(),
                cwd_slot: None,
                env: Env::default(),
            })
        });
        let previous = match old.filter(|old| old.cwd != position.cwd) {
            Some(old) => Some(old),
            None => self.previous().cloned(),
        };
        self.keep_older();
        (self.current, self.previous) = (Some(position.clone()), previous.clone());
        self.choices.retain(|choice| choice.caller != self.caller);
        self.choices.push(Choice {
            caller: self.caller.clone(),
            current: position,
            previous,
        });
        self.expired = self.expired.take().and_then(|mut expired| {
            expired.choices.retain(|lost| lost.caller != self.caller);
            (expired.cwd, expired.env, expired.env_files) = Default::default();
            (!expired.choices.is_empty()).then_some(expired)
        });
    }

    pub fn expired(&self) -> Option<Expired> {
        let mut expired = self.expired.clone()?;
        let choices = std::mem::take(&mut expired.choices);
        let lost = chosen(&choices, self.caller.as_ref(), |lost| {
            (lost.caller.as_ref(), &lost.cwd)
        });
        let last = choices.last().map(|lost| &lost.cwd);
        if let Some(lost) = lost.cloned() {
            expired.cwd = Some(lost.cwd);
            (expired.env, expired.env_files) = (lost.env, lost.env_files);
        } else if last.is_some() && last == expired.cwd.as_ref() {
            (expired.cwd, expired.env, expired.env_files) = Default::default();
        }
        Some(expired)
    }

    pub fn expire(self, stopped: Vec<String>, ttl_ms: u64) -> Option<Expired> {
        let slots = self.slots.into_iter();
        let (cwd, env) = match self.current {
            Some(position) => (Some(position.cwd), position.env),
            None => Default::default(),
        };
        let note = Expired {
            env: env.names(),
            env_files: env.paths(),
            cwd,
            slots: slots.map(|(name, slot)| (name, slot.dir)).collect(),
            stopped,
            ttl_ms,
            choices: self.choices.into_iter().map(Choice::lose).collect(),
        };
        let is_needed = note.cwd.is_some()
            || !note.choices.is_empty()
            || !note.slots.is_empty()
            || !note.stopped.is_empty();
        is_needed.then_some(note)
    }

    pub fn is_unused(&self) -> bool {
        self.current.is_none()
            && self.previous.is_none()
            && self.choices.is_empty()
            && self.slots.is_empty()
            && self.jobs.is_empty()
            && self.words.is_none()
            && self.first_run == self.next_run
    }

    pub fn place(&self, called_in: &Path) -> Result<Place, Error> {
        let is_chosen = self.current().is_some();
        if let Some(expired) = self.expired().filter(|_| !is_chosen)
            && let Some(cwd) = &expired.cwd
        {
            return Err(Error::new(ErrorCode::Expired, self.explain(&expired, cwd)));
        }
        let Some(position) = self.current() else {
            let dir = crate::targets::whole_path(called_in).map_err(|error| {
                let message = format!("cannot use the current directory: {error}");
                Error::new(ErrorCode::Directory, message)
            })?;
            return Ok(Place::new(dir));
        };
        if !position.cwd.as_path().is_dir() {
            let message = format!(
                "the directory of the session is gone: {}\nuse: {}",
                position.cwd.shown(),
                ash("use DIR")
            );
            return Err(Error::new(ErrorCode::Session, message));
        }
        let mut place = Place::new(position.cwd.clone().into());
        if let Some(slot) = &position.cwd_slot
            && self
                .slots
                .get(slot)
                .is_some_and(|slot| slot.dir == position.cwd)
        {
            place.label.clone_from(slot);
            place.slot = Some(slot.clone());
        }
        place.origin = Origin::Session;
        place.env = position.env.clone();
        Ok(place)
    }

    pub fn explain(&self, expired: &Expired, cwd: &Text) -> String {
        let id = &self.session_id;
        let time = crate::output::duration(expired.ttl_ms);
        let mut message = format!("session {id} was not used for {time} and has expired");
        if !expired.stopped.is_empty() {
            message += &format!(", and {} was stopped", expired.stopped.join(", "));
        }
        let mut args = vec!["use".to_owned(), cwd.shown().into_owned()];
        for file in &expired.env_files {
            args.extend(["--env-file".to_owned(), file.clone()]);
        }
        for name in &expired.env {
            args.extend(["--env".to_owned(), format!("{name}=VALUE")]);
        }
        message + "\nto go on there: " + &ash(&crate::text::command_line(&args))
    }

    pub fn slot(&self, name: &str) -> Result<Place, Error> {
        if let Some(slot) = self.slots.get(name) {
            if !slot.dir.as_path().is_dir() {
                let dir = slot.dir.shown();
                let message = format!("the directory of '{name}' is gone: {dir}");
                return Err(Error::new(ErrorCode::Directory, message));
            }
            return Ok(Place {
                label: name.to_owned(),
                slot: Some(name.to_owned()),
                origin: Origin::Slot,
                dir: slot.dir.clone(),
                env: slot.env.clone(),
                own_env: Env::default(),
            });
        }
        let lost = self
            .expired
            .as_ref()
            .and_then(|expired| expired.slots.get(name));
        Err(match lost {
            Some(dir) => {
                let args = ["bind", name, &dir.shown()].map(str::to_owned);
                let message = format!(
                    "session {} has expired, and with it the name '{name}'\nto bind it again: {}",
                    self.session_id,
                    ash(&crate::text::command_line(&args))
                );
                Error::new(ErrorCode::Expired, message)
            }
            None => self.unbound(&format!("no directory has the name '{name}'")),
        })
    }

    pub fn unbound(&self, problem: &str) -> Error {
        let names: Vec<&str> = self.slots.keys().map(String::as_str).collect();
        let names = match names.is_empty() {
            true => String::new(),
            false => format!("; there is {}", names.join(", ")),
        };
        let example = ash("bind NAME DIR");
        let message = format!("{problem}{names}\nto give one a name: {example}");
        Error::new(ErrorCode::Slot, message)
    }

    pub fn nearby(&self, given: &Path) -> String {
        let place = self.current().filter(|_| given.is_relative());
        let place = place.map(|position| position.cwd.as_path().join(given));
        match place.filter(|dir| dir.is_dir()) {
            Some(dir) => format!(
                " (paths count from where ash is called; the session has {})",
                dir.display()
            ),
            None => String::new(),
        }
    }

    pub fn name_job(&mut self, job: &Job) -> String {
        let word = |text: &str, length: usize| -> String {
            let is_allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
            let text = text.to_ascii_lowercase();
            let text = text.chars().take(length);
            let text: String = text.map(|c| if is_allowed(c) { c } else { '-' }).collect();
            text.trim_matches(['-', '_']).to_owned()
        };
        let label = word(&job.place.label, 20);
        let command = word(&job.script.nickname(), 16);
        let words = [label, command].into_iter().filter(|word| !word.is_empty());
        let words = words.collect::<Vec<_>>().join("-");
        loop {
            let random = RandomState::new().build_hasher().finish() as u16;
            let name = match is_name(&words) {
                true => format!("{words}-{random:04x}"),
                false => format!("job-{random:04x}"),
            };
            if !self.jobs.contains_key(&name) {
                self.jobs.insert(name.clone(), job.run);
                return name;
            }
        }
    }

    pub fn take_numbers(&mut self, count: u64) -> u64 {
        let first = self.next_run;
        self.next_run += count;
        first
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Id {
    Number(u64),
    Name(String),
}

impl Id {
    pub fn parse(text: &str) -> Result<Self, String> {
        if let Ok(number) = text.strip_prefix('#').unwrap_or(text).parse() {
            return Ok(Self::Number(number));
        }
        match is_name(text) {
            true => Ok(Self::Name(text.to_owned())),
            false => Err(format!(
                "'{text}' is neither the number of a run, such as 12 in `[api] #12`, nor the \
                 name of a job"
            )),
        }
    }
}

pub fn is_name(text: &str) -> bool {
    let is_first = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let is_allowed = |c: char| is_first(c) || c == '_' || c == '-';
    text.starts_with(is_first)
        && text.chars().all(is_allowed)
        && text.contains(|c: char| c.is_ascii_lowercase())
}

#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub(crate) root: PathBuf,
    pub(crate) folder: PathBuf,
    pub(crate) own_ttl: Option<Duration>,
    pub(crate) caller: Option<Text>,
}

impl Session {
    pub fn id_of_host(host: &str) -> String {
        let id = format!("claude-{host}");
        match is_valid(&id) {
            true => id,
            false => format!("claude-{:016x}", hash(host.as_bytes())),
        }
    }

    pub fn is_own(&self, job: &Job) -> bool {
        let Some(own) = self.caller.as_ref().map(Text::as_path) else {
            return true;
        };
        let place = job.place.dir.as_path();
        let caller = job.caller.as_ref().map_or(place, Text::as_path);
        let is_same = |dir: &Path| match (workspace(own), workspace(dir)) {
            (Some(own), Some(dir)) => own == dir,
            (None, None) => own.starts_with(dir) || dir.starts_with(own),
            _ => false,
        };
        is_same(caller) || workspace(caller).is_none() && workspace(own).is_some() && is_same(place)
    }

    fn workspace(&self) -> Option<Text> {
        let is_one = |dir: &&Text| workspace(dir.as_path()).is_some();
        self.caller.as_ref().filter(is_one).cloned()
    }

    pub fn open(given: Option<&str>, dir: &Path) -> Result<Self, Error> {
        let id = id(given, variable, dir)?;
        let caller = workspace(dir).unwrap_or(dir);
        let caller = Some(caller).filter(|dir| dir.is_absolute());
        Ok(Self {
            caller: caller.map(|dir| dir.to_owned().into()),
            ..Self::open_in(root()?, id, None)?
        })
    }

    pub(crate) fn open_in(
        root: PathBuf,
        id: String,
        own_ttl: Option<Duration>,
    ) -> Result<Self, Error> {
        private_folder(&root)?;
        let folder = root.join(&id);
        let session = Self {
            id,
            root,
            folder,
            own_ttl,
            caller: None,
        };
        if session.exists() {
            private_folder(&session.folder)?;
            let ttl = session.ttl()?;
            if session.is_expired(ttl) {
                cleanup::expire(&session, ttl)?;
            }
            session.touch();
        }
        cleanup::sweep_if_due(&session);
        Ok(session)
    }

    fn ttl(&self) -> Result<Option<Duration>, Error> {
        match self.own_ttl {
            Some(ttl) => Ok(Some(ttl)),
            None => session_ttl(variable),
        }
    }

    pub fn exists(&self) -> bool {
        self.folder.symlink_metadata().is_ok()
    }

    pub fn folder_id(&self) -> Option<FileId> {
        id_of(&self.folder)
    }

    pub(crate) fn renew_id(&self) -> Result<(), Error> {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_nanos() as u64).to_string();
        let written = replace(&self.folder.join(IDENTITY), now.as_bytes());
        written.map_err(|error| self.failed(&error))
    }

    pub fn strays(&self, records: &[Record]) -> Vec<(u64, Left)> {
        crate::cleanup::strays(&self.folder, records)
    }

    pub fn log(&self, run: u64) -> PathBuf {
        self.logs().join(format!("{run}.log"))
    }

    pub(crate) fn logs(&self) -> PathBuf {
        self.folder.join("logs")
    }

    pub fn record(&self, run: u64) -> PathBuf {
        self.folder.join("runs").join(format!("{run}.json"))
    }

    pub fn input(&self, text: &str) -> Result<Input, Error> {
        let _lock = self.lock()?;
        let path = self.folder.join(format!("input-{}", std::process::id()));
        let file = process::unnamed_file(&path, text.as_bytes());
        file.map(Input::from).map_err(|error| self.failed(&error))
    }

    pub fn keep(&self, kind: &str, text: &str) -> Result<PathBuf, Error> {
        let _lock = self.lock()?;
        let (time, id) = (now_ms(), std::process::id());
        let path = self
            .folder
            .join("logs")
            .join(format!("eval-{time}-{id}.{kind}"));
        let file = process::private_file(&path);
        let written = file.and_then(|mut file| io::Write::write_all(&mut file, text.as_bytes()));
        written.map_err(|error| self.failed(&error))?;
        Ok(path)
    }

    fn failed(&self, error: &io::Error) -> Error {
        let path = self.folder.display();
        let message = format!("cannot use the folder of the session, {path}: {error}");
        Error::new(ErrorCode::Session, message)
    }

    pub fn state(&self) -> Result<State, Error> {
        let path = self.folder.join(STATE);
        let bytes = match process::patiently(|| fs::read(&path)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut state = State::new(&self.id);
                state.caller = self.workspace();
                state.next_run = self.unused_number();
                return Ok(state);
            }
            Err(error) => return Err(self.failed(&error)),
        };
        if record::is_newer(&bytes) {
            return Err(self.newer(&path.display().to_string()));
        }
        let state = serde_json::from_slice(&bytes).map(|state| State {
            caller: self.workspace(),
            ..state
        });
        state.map_err(|error| {
            let message = match voice::is_own() {
                true => format!(
                    "the state of session {} is damaged: {error}\nto start it anew: {}",
                    self.id,
                    ash("end")
                ),
                false => format!("{} is damaged: {error}", path.display()),
            };
            Error::new(ErrorCode::Session, message)
        })
    }

    fn newer(&self, what: &str) -> Error {
        let name = voice::name();
        let message = format!("only a newer version of {name} can read {what}");
        Error::new(ErrorCode::Session, message)
    }

    pub(crate) fn is_newer(&self) -> bool {
        fs::read(self.folder.join(STATE)).is_ok_and(|bytes| record::is_newer(&bytes))
    }

    pub(crate) fn has_newer(&self, run: u64) -> bool {
        fs::read(self.record(run)).is_ok_and(|bytes| record::is_newer(&bytes))
    }

    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let _lock = self.lock()?;
        self.update_locked(change)
    }

    pub fn update_locked<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut state = self.state()?;
        let result = change(&mut state)?;
        if let Some(ttl) = self.ttl()? {
            state.ttl_ms = ttl.as_millis() as u64;
        }
        self.write(&state)?;
        Ok(result)
    }

    pub fn lock(&self) -> Result<File, Error> {
        for _ in 0..LOCK_TRIES {
            let folders = ["", "logs", "runs"].map(|name| self.folder.join(name));
            match folders.iter().try_for_each(|folder| create_folder(folder)) {
                Ok(()) => {}
                Err(error) if process::is_going(&error) && self.root.is_dir() => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(error) => return Err(self.failed(&error)),
            }
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(false);
            let path = self.folder.join(LOCK);
            let lock = match options.open(&path) {
                Ok(lock) => lock,
                Err(error) if process::is_going(&error) => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(error) => return Err(self.failed(&error)),
            };
            lock.lock().map_err(|error| self.failed(&error))?;
            if process::is_same_file(&lock, &path)
                && folders.iter().all(|folder| create_folder(folder).is_ok())
            {
                if cfg!(windows) && !self.folder.join(IDENTITY).exists() {
                    self.renew_id()?;
                }
                return Ok(lock);
            }
        }
        let message = format!(
            "session {} is ended again and again by other calls",
            self.id
        );
        Err(Error::new(ErrorCode::Session, message))
    }

    pub(crate) fn begin_anew(&self, note: Option<Expired>) -> Result<u64, Error> {
        let next_run = match self.state() {
            Ok(state) => state.next_run,
            Err(_) => self.unused_number(),
        };
        let mut state = State::new(&self.id);
        (state.first_run, state.next_run) = (next_run, next_run);
        if let Some(note) = &note {
            state.ttl_ms = note.ttl_ms;
        }
        state.expired = note;
        self.write(&state)?;
        Ok(next_run)
    }

    fn unused_number(&self) -> u64 {
        self.latest().map_or(1, |run| run + 1)
    }

    pub(crate) fn is_empty(&self) -> bool {
        let entries = ["logs", "runs"].map(|name| fs::read_dir(self.folder.join(name)));
        entries.into_iter().flatten().flatten().next().is_none()
    }

    pub fn latest(&self) -> Option<u64> {
        self.runs().into_iter().next()
    }

    pub fn runs(&self) -> Vec<u64> {
        let entries = fs::read_dir(self.folder.join("runs"));
        let number = |entry: fs::DirEntry| -> Option<u64> {
            let name = entry.file_name();
            name.to_str()?.strip_suffix(".json")?.parse().ok()
        };
        let entries = entries.into_iter().flatten().flatten();
        let mut runs: Vec<u64> = entries.filter_map(number).collect();
        runs.sort_unstable_by(|a, b| b.cmp(a));
        runs
    }

    pub fn records(&self) -> impl Iterator<Item = Record> {
        self.runs().into_iter().filter_map(|run| self.load(run))
    }

    pub fn load(&self, run: u64) -> Option<Record> {
        Record::load(&self.record(run))
    }

    pub fn known(&self, run: u64) -> Result<Option<Record>, Error> {
        match self.load(run) {
            None if self.has_newer(run) => Err(self.newer(&format!("the record of run {run}"))),
            record => Ok(record),
        }
    }

    pub fn find(&self, id: Option<&Id>) -> Result<Record, Error> {
        let name = &self.id;
        let missing = |message| Err(Error::new(ErrorCode::NotFound, message));
        let number = match id {
            Some(Id::Number(number)) => *number,
            Some(Id::Name(job)) => match self.state()?.jobs.get(job) {
                Some(number) => *number,
                None => {
                    let mut message = format!("session {name} has no job '{job}'");
                    let is_it = |record: &Record| record.job.name.as_ref() == Some(job);
                    if let Some(old) = self.records().find(is_it) {
                        let run = old.job.run;
                        let log = ash(&format!("log {run}"));
                        message += &format!(
                            " any more; it was #{run}, before the session has ended\nto see its \
                             log: {log}"
                        );
                    }
                    return missing(message);
                }
            },
            None => match self.latest() {
                Some(latest) => latest,
                None => return missing(format!("session {name} has no runs yet")),
            },
        };
        match (self.known(number)?, self.latest()) {
            (Some(record), _) => Ok(record),
            (None, None) => missing(format!("session {name} has no runs yet")),
            (None, Some(latest)) => missing(format!(
                "session {name} has no run {number}; the latest is {latest}"
            )),
        }
    }

    fn touch(&self) {
        let lock = OpenOptions::new().write(true).open(self.folder.join(LOCK));
        let _ = lock.and_then(|lock| lock.set_modified(SystemTime::now()));
    }

    pub(crate) fn is_note_older_than(&self, limit: Duration) -> bool {
        let age = cleanup::age(&self.folder.join(STATE));
        age.is_some_and(|age| age > limit)
            && self.state().is_ok_and(|state| state.expired.is_some())
    }

    fn write(&self, state: &State) -> Result<(), Error> {
        let bytes = serde_json::to_vec_pretty(state).map_err(io::Error::from);
        bytes
            .and_then(|bytes| replace(&self.folder.join(STATE), &bytes))
            .map_err(|error| self.failed(&error))
    }

    pub(crate) fn is_expired(&self, ttl: Option<Duration>) -> bool {
        let ages = [LOCK, "runs"].map(|name| cleanup::age(&self.folder.join(name)));
        let Some(age) = ages.into_iter().flatten().min() else {
            return false;
        };
        let ttl = |state: Option<&State>| {
            let own = state.map(|state| Duration::from_millis(state.ttl_ms));
            ttl.or(own).unwrap_or(DEFAULT_SESSION_TTL)
        };
        let state = self.state().ok();
        let ttl = ttl(state.as_ref());
        let is_over = |state: State| state.expired.is_some() || state.is_unused();
        if ttl.is_zero() || age <= ttl || state.is_some_and(is_over) {
            return false;
        }
        let is_waited_for = |record: Record| record.job.name.is_none() && record.is_open();
        !self.is_newer() && !self.records().any(is_waited_for)
    }
}

pub(crate) fn id_of(folder: &Path) -> Option<FileId> {
    for _ in 0..LOCK_TRIES {
        let (device, number, created) = process::folder_id(folder)?;
        if cfg!(unix) {
            return Some((device, number, created));
        }
        let own = fs::read_to_string(folder.join(IDENTITY)).ok();
        if let Some(own) = own.and_then(|own| own.parse().ok()) {
            return Some((device, number, own));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

pub(crate) fn first_run(folder: &Path) -> Option<u64> {
    #[derive(Deserialize)]
    struct Part {
        #[serde(default)]
        first_run: u64,
    }
    let part: Part = serde_json::from_slice(&fs::read(folder.join(STATE)).ok()?).ok()?;
    Some(part.first_run)
}

#[cfg(unix)]
pub(crate) fn root() -> Result<PathBuf, Error> {
    let user = unsafe { libc::geteuid() };
    Ok(temporary_folder()?.join(format!("ash-{user}")))
}

#[cfg(windows)]
pub(crate) fn root() -> Result<PathBuf, Error> {
    Ok(temporary_folder()?.join("ash"))
}

fn temporary_folder() -> Result<PathBuf, Error> {
    let folder = std::env::temp_dir();
    crate::targets::whole_path(&folder).map_err(|error| {
        let message = format!(
            "cannot use the folder for temporary files, {}: {error}",
            folder.display()
        );
        Error::new(ErrorCode::Session, message)
    })
}

pub fn workspace(dir: &Path) -> Option<&Path> {
    let is_top = |dir: &&Path| [".git", ".jj"].iter().any(|name| dir.join(name).exists());
    dir.ancestors().find(is_top)
}

fn id(
    given: Option<&str>,
    env: impl Fn(&str) -> Option<OsString>,
    dir: &Path,
) -> Result<String, Error> {
    let variable = env("ASH_SESSION").filter(|id| !id.is_empty());
    let variable = variable.map(|id| (id.to_string_lossy().into_owned(), "ASH_SESSION"));
    let given = given.map(|id| (id.to_owned(), "--session"));
    if let Some((given, source)) = given.or(variable) {
        return match is_valid(&given) {
            true => Ok(given),
            false => Err(Error::usage(format!(
                "invalid value '{given}' for {source}: only letters, digits, '.', '_' and '-' can \
                 be used, and at most {MAX_ID} of them"
            ))),
        };
    }
    if let Some(host) = env("CLAUDE_CODE_SESSION_ID").filter(|id| !id.is_empty()) {
        return Ok(Session::id_of_host(&host.to_string_lossy()));
    }
    if dir.as_os_str().is_empty() {
        let message = "the current directory is gone";
        return Err(Error::new(ErrorCode::Directory, message));
    }
    let top = workspace(dir).unwrap_or(dir);
    let name = top.file_name().unwrap_or_default().to_string_lossy();
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let name = name.chars().take(40);
    let name: String = name.map(|c| if is_allowed(c) { c } else { '_' }).collect();
    let hash = hash(top.as_os_str().as_encoded_bytes()) as u32;
    Ok(format!("{name}-{hash:08x}"))
}

fn is_valid(id: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    !id.is_empty() && id.chars().all(is_allowed) && id.len() <= MAX_ID && id != "." && id != ".."
}

pub(crate) fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub(crate) fn private_folder(path: &Path) -> Result<(), Error> {
    create_folder(path).map_err(|error| {
        let message = format!("cannot use {}: {error}", path.display());
        Error::new(ErrorCode::Session, message)
    })
}

#[cfg(unix)]
fn create_folder(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    let created = fs::DirBuilder::new().mode(0o700).create(path);
    if let Err(error) = created
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    let metadata = path.symlink_metadata()?;
    if !metadata.is_dir() {
        return Err(io::Error::other("it is not a directory"));
    }
    if metadata.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other("it belongs to another user"));
    }
    if metadata.mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(windows)]
fn create_folder(path: &Path) -> io::Result<()> {
    if let Err(error) = fs::create_dir(path)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    match path.symlink_metadata()?.is_dir() {
        true => Ok(()),
        false => Err(io::Error::other("it is not a directory")),
    }
}

pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = process::private_file(&temporary)?;
    file.write_all(bytes)?;
    drop(file);
    process::patiently(|| fs::rename(&temporary, path))
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id_of(vars: &[(&str, &str)], dir: &str) -> Result<String, Error> {
        let env = |name: &str| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| value.into())
        };
        id(None, env, Path::new(dir))
    }

    #[test]
    fn the_id_comes_from_the_most_exact_source() {
        let host = ("CLAUDE_CODE_SESSION_ID", "0b1c-22");
        let own = ("ASH_SESSION", "task-42");
        assert_eq!(id_of(&[host, own], "/x").unwrap(), "task-42");
        assert_eq!(id_of(&[host], "/x").unwrap(), "claude-0b1c-22");
        assert_eq!(
            id_of(&[host, ("ASH_SESSION", "")], "/x").unwrap(),
            "claude-0b1c-22"
        );
        let odd = id_of(&[("CLAUDE_CODE_SESSION_ID", "../a b")], "/x").unwrap();
        assert!(is_valid(&odd), "{odd}");

        let plain = id_of(&[], "/no/such/目录 x").unwrap();
        assert_eq!(
            plain,
            "___x-5d2c4a48".replace("5d2c4a48", &plain[plain.len() - 8..])
        );
        assert_ne!(plain, id_of(&[], "/no/other/目录 x").unwrap());
        assert_eq!(hash(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn an_id_does_not_leave_its_folder() {
        for id in [".", "..", "a/b", "a\\b", "a b", "漢", &"x".repeat(101)] {
            let error = id_of(&[("ASH_SESSION", id)], "/x").unwrap_err();
            assert_eq!(error.code, ErrorCode::Usage, "{id}");
        }
        assert!(id_of(&[("ASH_SESSION", "a.B_c-1")], "/x").is_ok());
    }

    #[test]
    fn all_directories_of_a_worktree_have_one_session() {
        let top = std::env::temp_dir().join(format!("ash-session-{}", std::process::id()));
        fs::create_dir_all(top.join("a/b")).unwrap();
        let of = |dir: &Path| id(None, |_| None, dir).unwrap();
        let outside = of(&top);
        fs::write(top.join(".git"), "gitdir: x\n").unwrap();
        assert_eq!(of(&top), of(&top.join("a/b")));
        for name in [".git", ".jj"] {
            fs::create_dir(top.join("a").join(name)).unwrap();
            assert_ne!(of(&top), of(&top.join("a/b")), "{name}");
            assert_eq!(of(&top.join("a")), of(&top.join("a/b")), "{name}");
            fs::remove_dir(top.join("a").join(name)).unwrap();
        }
        fs::remove_file(top.join(".git")).unwrap();
        fs::create_dir(top.join(".jj")).unwrap();
        assert_eq!([of(&top), of(&top.join("a/b"))], [&*outside, &*outside]);
        fs::remove_dir_all(top).unwrap();
    }
}
