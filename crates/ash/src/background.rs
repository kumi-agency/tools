use std::env;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::capture::Mode;
use crate::cleanup::{end_groups, end_left};
use crate::client::{Connection, Input, Takes};
use crate::cmdline::Script;
use crate::config::{Overrides, ROTATE_AT};
use crate::fold::clean;
use crate::http::{self, Url};
use crate::jobs::check_variables;
use crate::model::{Error, ErrorCode};
use crate::process::{self, STOP_SOME};
use crate::protocol::{Job, LogLimit, Start, Status};
use crate::record::{Record, stop_file};
use crate::session::{Id, Session};
use crate::supervisor::{LAST_WAIT, STOP_GRACE};
use crate::targets::{Place, directory};
use crate::text::ash;
use crate::voice::{self, command};

const FIRST_LOOK: Duration = Duration::from_millis(300);
const POLL: [Duration; 2] = [Duration::from_millis(5), Duration::from_millis(50)];
const ASK_AGAIN: Duration = Duration::from_millis(100);
const ASK_BESIDES: Duration = Duration::from_secs(5);
const FREE_PORT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub port: Option<u16>,
    pub pattern: Option<String>,
    #[serde(default)]
    pub http: Option<Url>,
    pub timeout_ms: u64,
}

impl Ready {
    pub fn has_condition(&self) -> bool {
        self.port.is_some() || self.pattern.is_some() || self.http.is_some()
    }

    fn ports(&self) -> impl Iterator<Item = u16> {
        let of_url = self.http.as_ref().map(|url| url.port);
        self.port.into_iter().chain(of_url)
    }
}

pub struct NewJob {
    pub name: String,
    pub place: Place,
    pub script: Script,
    pub ready: Ready,
    pub input: Option<Input>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beginning {
    Runs,
    Ended,
    NotReady,
}

pub struct Started {
    pub record: Record,
    pub beginning: Beginning,
    pub waited: Duration,
    pub last_answer: Option<String>,
}

pub fn start(new: NewJob, session: &Session) -> Result<Started, Error> {
    let launched = launch(new, session, true)?;
    launched.connection.leave(&launched.job);
    launched.watch.begin(&launched.job)
}

pub struct Launched {
    pub connection: Connection,
    pub job: Job,
    pub watch: Watch,
}

pub fn launch(new: NewJob, session: &Session, copy: bool) -> Result<Launched, Error> {
    let watch = Watch::new(new.ready.clone())?;
    check_variables([&new.place])?;
    check_ports(&new.ready, session)?;

    let lock = session.lock()?;
    let job = session.update_locked(|state| {
        let old = state.jobs.get(&new.name).and_then(|run| session.load(*run));
        if let Some(old) = old.filter(Record::is_open) {
            let message = format!(
                "{} still runs\nto start it anew: {}\nto stop it: {}",
                old.title(),
                ash(&format!("restart {}", new.name)),
                ash(&format!("stop {}", new.name))
            );
            return Err(Error::new(ErrorCode::Running, message));
        }
        let run = state.take_numbers(1);
        state.jobs.insert(new.name.clone(), run);
        Ok(Job {
            run,
            call: run,
            name: Some(new.name.clone()),
            place: new.place,
            script: new.script,
            options: Overrides::default(),
            timeout_ms: None,
            capture: Mode::Merged,
            takes_stdin: new.input.is_some(),
            log: session.log(run).into(),
            record: session.record(run).into(),
            log_limit: LogLimit::Rotate(ROTATE_AT),
            ready: Some(new.ready),
            tag: None,
            inherited: inherited(),
            caller: session.caller.clone(),
        })
    })?;
    let start = Start {
        jobs: vec![job.clone()],
        folder: session.folder_id(),
        is_locked: true,
        concurrency: 1,
        fail_fast: false,
        is_alone: false,
        name: None,
    };
    let mut connection = Connection::open(
        start,
        Takes {
            input: new.input,
            copy,
            signals: false,
        },
    )?;
    connection.wait_for_record(job.record.as_path());
    drop(lock);
    Ok(Launched {
        connection,
        job,
        watch,
    })
}

pub fn check_ports(ready: &Ready, session: &Session) -> Result<(), Error> {
    let Some(port) = ready.ports().find(|port| accepts(*port)) else {
        return Ok(());
    };
    let message = format!("port {port} is already in use, so it could not tell when this is ready");
    Err(Error::new(
        ErrorCode::Port,
        message + &user_of(port, session),
    ))
}

fn user_of(port: u16, session: &Session) -> String {
    let is_user = |record: &Record| {
        let ready = record.job.ready.as_ref();
        ready.is_some_and(|ready| ready.ports().any(|other| other == port)) && record.is_open()
    };
    match running(session).into_iter().find(is_user) {
        Some(record) => format!(
            "\nit is that of {}; to stop it: {}",
            record.title(),
            command("stop", record.job.run, "")
        ),
        None => String::new(),
    }
}

enum Answer {
    Accepted,
    Status(u16),
}

pub struct Watch {
    ready: Ready,
    pattern: Option<Regex>,
    has_matched: bool,
    read: u64,
    line: Vec<u8>,
    has_listened: bool,
    has_answered: bool,
    questions: Vec<Receiver<Result<Answer, String>>>,
    ask_at: Instant,
    last_answer: Option<String>,
    deadline: Option<Instant>,
}

impl Watch {
    pub fn new(ready: Ready) -> Result<Self, Error> {
        let pattern = ready.pattern.as_deref().map(Regex::new).transpose();
        let pattern = pattern.map_err(|error| {
            let what = voice::either("--wait-pattern", "the pattern");
            Error::usage(format!("{what} is no regular expression: {error}"))
        })?;
        Ok(Self {
            has_matched: pattern.is_none(),
            has_answered: ready.http.is_none(),
            ready,
            pattern,
            read: 0,
            line: Vec::new(),
            has_listened: false,
            questions: Vec::new(),
            ask_at: Instant::now(),
            last_answer: None,
            deadline: None,
        })
    }

    pub fn begin(mut self, job: &Job) -> Result<Started, Error> {
        let load = || {
            let record = Record::load(job.record.as_path());
            record.ok_or_else(|| {
                Error::io(voice::either(
                    "the record of the job is gone, as after 'ash end --delete-logs'",
                    "the record of the run is gone",
                ))
            })
        };
        let started_at = Instant::now();
        let limit = Duration::from_millis(self.ready.timeout_ms);
        self.deadline = (!limit.is_zero()).then(|| started_at + limit);
        let beginning = self.wait(job.log.as_path(), || Ok(load()?.is_open()))?;
        let mut record = load()?;
        if beginning == Beginning::Runs && self.ready.has_condition() {
            let mut pause = Pause::default();
            while record.pid().is_none() && record.is_open() && pause.start.elapsed() < FIRST_LOOK {
                pause.take();
                record = load()?;
            }
        }
        Ok(Started {
            record,
            beginning,
            waited: started_at.elapsed(),
            last_answer: self.last_answer.filter(|_| !self.has_answered),
        })
    }

    fn wait(
        &mut self,
        log: &Path,
        is_open: impl Fn() -> Result<bool, Error>,
    ) -> Result<Beginning, Error> {
        let has_condition = self.ready.has_condition();
        let limit = match has_condition {
            true => Duration::from_millis(self.ready.timeout_ms),
            false => FIRST_LOOK,
        };
        let mut pause = Pause::default();
        loop {
            if !is_open()? {
                return Ok(Beginning::Ended);
            }
            if has_condition && self.is_ready(log) {
                return Ok(Beginning::Runs);
            }
            if !limit.is_zero() && pause.start.elapsed() >= limit {
                return Ok(match has_condition {
                    true => Beginning::NotReady,
                    false => Beginning::Runs,
                });
            }
            pause.take();
        }
    }

    fn is_ready(&mut self, log: &Path) -> bool {
        self.has_matched = self.has_matched || self.read_on(log);
        self.has_matched && self.ready.port.is_none_or(accepts) && self.is_answered()
    }

    fn is_answered(&mut self) -> bool {
        let Some(url) = self.ready.http.as_ref().filter(|_| !self.has_answered) else {
            return true;
        };
        let (mut has_answered, mut has_listened, mut last) = (false, false, None);
        self.questions.retain(|question| match question.try_recv() {
            Ok(Ok(Answer::Accepted)) => {
                has_listened = true;
                true
            }
            Ok(Ok(Answer::Status(200..400))) => {
                has_answered = true;
                false
            }
            Ok(Ok(Answer::Status(status))) => {
                last = Some(format!("{url} has answered with {status}"));
                false
            }
            Ok(Err(problem)) => {
                last = Some(format!("{url} {problem}"));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        self.has_answered = has_answered;
        if has_listened && !std::mem::replace(&mut self.has_listened, true) {
            self.last_answer = Some(format!("{url} has not answered"));
        }
        if let Some(last) = last {
            self.last_answer = Some(last);
            self.ask_at = self.ask_at.min(Instant::now() + ASK_AGAIN);
        }
        if !has_answered && Instant::now() >= self.ask_at {
            let (sender, question) = mpsc::channel();
            let (asked, deadline) = (url.clone(), self.deadline);
            thread::spawn(move || {
                let accepted = || drop(sender.send(Ok(Answer::Accepted)));
                let status = asked.ask(deadline, accepted);
                let _ = sender.send(status.map(Answer::Status));
            });
            if self.questions.is_empty() && self.last_answer.is_none() {
                self.last_answer = Some(format!("{url} has not answered"));
            }
            self.questions.push(question);
            self.ask_at = Instant::now() + ASK_BESIDES;
        }
        has_answered
    }

    fn read_on(&mut self, log: &Path) -> bool {
        let Some(pattern) = &self.pattern else {
            return true;
        };
        let mut bytes = Vec::new();
        let _ = fs::File::open(log).and_then(|mut file| {
            if file.metadata()?.len() < self.read {
                self.read = 0;
                self.line.clear();
            }
            file.seek(SeekFrom::Start(self.read))?;
            file.read_to_end(&mut bytes)
        });
        self.read += bytes.len() as u64;
        self.line.append(&mut bytes);
        let text = String::from_utf8_lossy(&self.line);
        let mut lines = text.split(['\n', '\r']);
        let is_match = lines.any(|line| pattern.is_match(&clean(line.into())));
        let end = self.line.iter().rposition(|byte| *byte == b'\n');
        self.line.drain(..end.map_or(0, |end| end + 1));
        is_match
    }
}

fn accepts(port: u16) -> bool {
    http::connect(&http::LOCAL, port).is_some()
}

struct Pause {
    start: Instant,
    next: Duration,
}

impl Default for Pause {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            next: POLL[0],
        }
    }
}

impl Pause {
    fn take(&mut self) {
        thread::sleep(self.next);
        self.next = (self.next * 5 / 4).min(POLL[1]);
    }
}

pub struct Restarted {
    pub stopped: Stopped,
    pub started: Started,
    pub missing: Vec<String>,
}

pub fn missing(job: &Job) -> Result<Vec<String>, Error> {
    let variables = job.place.variables()?;
    let is_missing =
        |name: &&String| env::var_os(name).is_none() && !variables.contains_key(&***name);
    Ok(job.inherited.iter().filter(is_missing).cloned().collect())
}

pub fn inherited() -> Vec<String> {
    let names = env::vars_os().filter_map(|(name, _)| name.into_string().ok());
    let is_own = |name: &String| {
        matches!(
            &**name,
            "_" | "PWD" | "OLDPWD" | "SHLVL" | crate::process::MARK | crate::process::WITNESS
        )
    };
    let mut names: Vec<String> = names.filter(|name| !is_own(name)).collect();
    names.sort_unstable();
    names
}

pub fn restart(record: Record, session: &Session) -> Result<Restarted, Error> {
    let title = record.title();
    let job = &record.job;
    let Some(name) = job.name.clone() else {
        let message = format!(
            "{title} did not run in the background\nto run it again: {}",
            ash(&format!("again {}", job.run))
        );
        return Err(Error::usage(message));
    };
    if job.takes_stdin {
        let message = format!("{title} has read an input, which is not kept");
        return Err(Error::usage(message));
    }
    let latest = session.state()?.jobs.get(&name).copied();
    let latest = latest.and_then(|run| session.load(run));
    if let Some(latest) = latest.filter(|latest| latest.job.run != job.run && latest.is_open()) {
        let message = format!(
            "{name} is now #{}\nto restart that one: {}",
            latest.job.run,
            ash(&format!("restart {name}"))
        );
        return Err(Error::usage(message));
    }
    directory(job.place.dir.as_path(), Path::new("/"))?;
    let missing = missing(job)?;
    let new = NewJob {
        name,
        place: job.place.clone(),
        script: job.script.clone(),
        ready: job.ready.clone().unwrap_or_default(),
        input: None,
    };

    let stopped = stop(vec![record], STOP_GRACE, session)?.remove(0);
    let gone = |error: Error| {
        if error.code == ErrorCode::Running {
            let message = format!(
                "another call has started it in the meantime: {}",
                error.message
            );
            return Error::new(error.code, message);
        }
        let message = format!(
            "{title} is stopped, and nothing runs in its place: {}",
            error.message
        );
        Error::new(error.code, message)
    };
    let mut pause = Pause::default();
    while let Some(port) = new.ready.ports().find(|port| accepts(*port)) {
        if pause.start.elapsed() > FREE_PORT {
            let message = format!("port {port} is still in use by another process");
            return Err(gone(Error::new(ErrorCode::Port, message)));
        }
        pause.take();
    }
    let started = start(new, session).map_err(gone)?;
    Ok(Restarted {
        stopped,
        started,
        missing,
    })
}

pub fn find(ids: &[Id], session: &Session) -> Result<Vec<Record>, Error> {
    let mut records: Vec<Record> = Vec::new();
    for id in ids {
        let record = session.find(Some(id))?;
        if records.iter().all(|other| other.job.run != record.job.run) {
            records.push(record);
        }
    }
    Ok(records)
}

pub fn running(session: &Session) -> Vec<Record> {
    session.records().filter(Record::is_open).collect()
}

pub fn wait(
    mut records: Vec<Record>,
    limit: Option<Duration>,
    session: &Session,
) -> Result<Vec<Record>, Error> {
    let mut pause = Pause::default();
    loop {
        for record in records.iter_mut().filter(|record| record.is_open()) {
            let now = session.load(record.job.run);
            let now = now.filter(|now| now.supervisor == record.supervisor);
            *record = now.ok_or_else(|| {
                let message = "the session was deleted meanwhile, and with it everything in it";
                Error::new(ErrorCode::Session, message)
            })?;
        }
        let is_over = limit.is_some_and(|limit| pause.start.elapsed() >= limit);
        if is_over || !records.iter().any(Record::is_open) {
            return Ok(records);
        }
        pause.take();
    }
}

pub struct Stopped {
    pub record: Record,
    pub was_running: bool,
    pub left: usize,
}

pub fn stop(
    records: Vec<Record>,
    grace: Duration,
    session: &Session,
) -> Result<Vec<Stopped>, Error> {
    let strays = session.strays(&records);
    let stop = |record: Record| {
        let strays = strays.iter().filter(|(run, _)| *run == record.job.run);
        let mut left = record.left();
        left.extend(strays.map(|(_, left)| left.clone()));
        end_groups(left.iter(), grace);
        let was_running = record.is_open();
        Ok(Stopped {
            record: match was_running {
                true => {
                    let record = stop_one(record, grace, session)?;
                    end_left(&record, grace);
                    record
                }
                false => record,
            },
            was_running,
            left: left.iter().map(|left| left.members.len()).sum(),
        })
    };
    thread::scope(|scope| {
        let threads: Vec<_> = records
            .into_iter()
            .map(|record| scope.spawn(|| stop(record)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join());
        results
            .map(|result| result.expect("it does not panic"))
            .collect()
    })
}

fn stop_one(record: Record, grace: Duration, session: &Session) -> Result<Record, Error> {
    let title = record.title();
    let file = stop_file(record.job.record.as_path());
    let failed = |error| Error::io(format!("cannot stop {title}: {error}"));
    fs::write(&file, grace.as_millis().to_string()).map_err(failed)?;
    process::signal(record.supervisor, STOP_SOME);
    let limit = grace + LAST_WAIT + LAST_WAIT;
    let mut stopped = wait(vec![record], Some(limit), session)?.remove(0);
    let _ = fs::remove_file(&file);
    if stopped.is_open() {
        process::kill(stopped.supervisor);
        process::end_groups(&stopped.groups, Duration::ZERO);
        stopped.outcome.status = Status::Lost;
    }
    Ok(stopped)
}
