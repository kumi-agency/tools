use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use crate::background::{self, Beginning, Watch};
use crate::capture::Mode;
use crate::client::Connection;
use crate::cmdline::Script;
use crate::config::{DEFAULT_JOB_TIMEOUT, LOG_LIMIT, Overrides, ROTATE_AT};
use crate::env_file;
use crate::excerpt;
use crate::fold::Body;
use crate::jobs::{self, Which};
use crate::output::{RUNNING_LINES, Target, silent_ms};
use crate::protocol::{Job, LogLimit, Start};
use crate::record::Record;
use crate::secrets::Secrets;
use crate::session::{Id, Session};
use crate::targets::{Place, directory, whole_path};
use crate::text::Text;
use crate::voice::{self, Voice};
use crate::{cleanup, supervisor};

pub use crate::model::{Error, ErrorCode};
pub use crate::protocol::{Masked, Status};
pub use crate::voice::Hint;

const FOLDER: &str = "jobs";
const SESSION: &str = "main";

static IS_READY: AtomicBool = AtomicBool::new(false);

pub fn init() {
    let command = std::env::args_os().nth(1);
    let result = match command.as_ref().and_then(|command| command.to_str()) {
        Some(supervisor::COMMAND) => supervisor::main(),
        Some(cleanup::COMMAND) => cleanup::main(),
        #[cfg(windows)]
        Some(crate::process::ASK) => {
            let numbers = std::env::args()
                .skip(2)
                .filter_map(|number| number.parse().ok());
            crate::process::ask_from_console(&numbers.collect::<Vec<_>>())
        }
        _ => {
            IS_READY.store(true, Ordering::Relaxed);
            return;
        }
    };
    std::process::exit(i32::from(result.is_err()));
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Command {
    form: Form,
    pub dir: PathBuf,
    pub label: Option<String>,
    pub env: Vec<(String, OsString)>,
    pub env_files: Vec<PathBuf>,
    pub tag: Option<String>,
    pub ready: Option<Ready>,
    pub time_limit: Option<Duration>,
    pub input: Option<Vec<u8>>,
    pub allows_failures: bool,
}

impl Command {
    pub fn program(dir: &Path, words: &[OsString]) -> Self {
        Self::new(dir, Form::Program(words.to_vec()))
    }

    pub fn line(dir: &Path, line: &str) -> Self {
        Self::new(dir, Form::Line(line.to_owned()))
    }

    pub fn shell(dir: &Path, text: &str) -> Self {
        Self::new(dir, Form::Shell(text.to_owned()))
    }

    fn new(dir: &Path, form: Form) -> Self {
        Self {
            form,
            dir: dir.to_owned(),
            label: None,
            env: Vec::new(),
            env_files: Vec::new(),
            tag: None,
            ready: None,
            time_limit: Some(DEFAULT_JOB_TIMEOUT),
            input: None,
            allows_failures: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ready {
    pub port: Option<u16>,
    pub http: Option<String>,
    pub pattern: Option<String>,
}

impl Ready {
    fn checked(self) -> Result<background::Ready, Error> {
        let url = |text: String| {
            let url = text.parse();
            url.map_err(|problem| Error::usage(format!("'{text}': {problem}")))
        };
        let ready = background::Ready {
            port: self.port,
            http: self.http.map(url).transpose()?,
            pattern: self.pattern,
            timeout_ms: 0,
        };
        if !ready.has_condition() {
            return Err(Error::usage("nothing is said about when it is ready"));
        }
        Watch::new(ready.clone())?;
        Ok(ready)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Readiness {
    pub state: ReadyState,
    pub run: Run,
    pub waited_ms: u64,
    pub last_answer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadyState {
    Ready,
    NotReady,
    Ended,
}

#[derive(Debug, Clone)]
enum Form {
    Program(Vec<OsString>),
    Line(String),
    Shell(String),
}

impl Form {
    fn script(self) -> Result<Script, Error> {
        match self {
            Self::Program(words) => {
                let words: Vec<Text> = words.into_iter().map(Text).collect();
                let script = Script::from_argv(&words);
                script.ok_or_else(|| Error::usage("there is no command to run"))
            }
            Self::Line(line) => Script::parse(&line)
                .map_err(|problem| Error::new(ErrorCode::UnsupportedSyntax, problem.to_string())),
            Self::Shell(text) => Ok(Script::from_shell(&Text(text.into()))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Run {
    pub number: u64,
    pub status: Status,
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<String>,
    pub signal: Option<String>,
    pub started_at_ms: u64,
    pub duration_ms: u64,
    pub time_limit_ms: Option<u64>,
    pub dir: String,
    pub command: String,
    pub tag: Option<String>,
    pub pid: Option<u32>,
    pub silent_ms: Option<u64>,
}

impl Run {
    fn of(record: &Record) -> Self {
        let now = record.now();
        let is_running = now.status == Status::Running;
        Self {
            number: record.job.run,
            status: now.status,
            exit_code: now.code(),
            mismatch: now.mismatch.map(|found| found.text),
            signal: now.signal,
            started_at_ms: record.started_at,
            duration_ms: now.duration_ms,
            time_limit_ms: record.job.timeout_ms,
            dir: record.job.place.dir.shown().into_owned(),
            command: Secrets::of(&record.job.place)
                .hide(&record.job.script.source())
                .into_owned(),
            tag: record.job.tag.clone(),
            pid: record.pid(),
            silent_ms: silent_ms(record.job.log.as_path()).filter(|_| is_running),
        }
    }

    pub fn is_running(&self) -> bool {
        self.status.is_open()
    }

    pub fn is_ok(&self) -> bool {
        self.status == Status::Exited && self.exit_code == Some(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines {
    Range(usize, Option<usize>),
    Last(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Printed {
    pub run: Run,
    pub output: String,
    pub truncated: bool,
    pub more: Option<String>,
    pub omitted_lines: usize,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub total_lines: usize,
    pub first_line: usize,
    pub next_line: Option<usize>,
    pub unfinished: Option<String>,
    pub error_lines: usize,
    pub error_lines_shown: usize,
    pub failed_tests: usize,
    pub failed_tests_unlisted: usize,
    pub reasons_left_out: usize,
    pub masked_failures: Vec<Masked>,
    pub notes: Vec<String>,
}

#[derive(Clone)]
pub struct Host {
    session: Session,
    voice: Voice,
    has_commands: bool,
}

impl Host {
    pub fn open(
        state_dir: &Path,
        name: &str,
        write: impl Fn(&Hint<'_>) -> String + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        if !IS_READY.load(Ordering::Relaxed) {
            return Err(Error::usage("ash::embed::init was not called in main"));
        }
        let voice = Voice::new(name, write);
        let voice = voice.ok_or_else(|| Error::usage(format!("'{name}' cannot be a name")))?;
        let failed = |error: io::Error| {
            let message = format!("cannot use {}: {error}", state_dir.display());
            Error::new(ErrorCode::Session, message)
        };
        std::fs::create_dir_all(state_dir).map_err(failed)?;
        let root = whole_path(state_dir).map_err(failed)?.join(FOLDER);
        let never = Some(Duration::ZERO);
        let session = voice.speaks(|| Session::open_in(root, SESSION.to_owned(), never))?;
        Ok(Self {
            session,
            voice,
            has_commands: true,
        })
    }

    pub fn without_commands(mut self) -> Self {
        self.has_commands = false;
        self
    }

    pub fn start(&self, command: Command) -> Result<Run, Error> {
        self.voice.speaks(|| self.start_in_voice(command))
    }

    fn start_in_voice(&self, command: Command) -> Result<Run, Error> {
        let session = &self.session;
        let script = command.form.script()?;
        let current = std::env::current_dir().unwrap_or_default();
        let mut place = Place::new(directory(&command.dir, &current)?);
        if let Some(label) = command.label {
            place.label = label;
        }
        for (name, value) in command.env {
            if name.is_empty() || name.contains(['=', '\0']) {
                let message = format!("'{name}' cannot be the name of a variable");
                return Err(Error::usage(message));
            }
            place.own_env.vars.insert(name, Text(value));
        }
        place.own_env.files = env_file::paths(command.env_files, &current);
        jobs::check_variables([&place])?;
        let ready = command.ready.map(Ready::checked).transpose()?;
        if let Some(ready) = &ready {
            background::check_ports(ready, session)?;
        }
        let take =
            |state: &mut crate::session::State| Ok((state.take_numbers(1), session.folder_id()));
        let (run, folder) = session.update(take)?;
        let input = command.input.map(|content| session.input(&content));
        let input = input.transpose()?;
        let job = Job {
            run,
            call: run,
            name: None,
            place,
            script,
            options: Overrides {
                allow_failures: command.allows_failures,
                ..Overrides::default()
            },
            timeout_ms: command.time_limit.map(|limit| limit.as_millis() as u64),
            capture: Mode::Merged,
            takes_stdin: input.is_some(),
            log: session.log(run).into(),
            record: session.record(run).into(),
            log_limit: match command.time_limit {
                Some(_) => LogLimit::End(LOG_LIMIT),
                None => LogLimit::Rotate(ROTATE_AT),
            },
            ready,
            tag: command.tag,
            inherited: Vec::new(),
            caller: None,
        };
        let start = Start {
            jobs: vec![job],
            folder,
            is_locked: false,
            concurrency: 1,
            fail_fast: false,
            is_alone: true,
            name: Some(self.voice.name().to_owned()),
        };
        Connection::start_alone(start, input)?;
        self.run(run)
    }

    pub fn run(&self, number: u64) -> Result<Run, Error> {
        Ok(Run::of(&self.record(number)?))
    }

    fn record(&self, number: u64) -> Result<Record, Error> {
        let record = self.voice.speaks(|| self.session.known(number))?;
        record.ok_or_else(|| {
            let message = match self.session.latest() {
                Some(latest) => format!("there is no run {number}; the latest is {latest}"),
                None => format!("there is no run {number}, and no other"),
            };
            Error::new(ErrorCode::NotFound, message)
        })
    }

    pub fn runs(&self) -> Result<Vec<Run>, Error> {
        let session = &self.session;
        self.voice.speaks(|| {
            let _lock = session.exists().then(|| session.lock()).transpose()?;
            let records = session.runs().into_iter();
            let records = records.filter_map(|run| session.known(run).transpose());
            records.map(|record| Ok(Run::of(&record?))).collect()
        })
    }

    pub fn wait(&self, number: u64, limit: Option<Duration>) -> Result<Run, Error> {
        let records = vec![self.record(number)?];
        let records = background::wait(records, limit, &self.session)?;
        Ok(Run::of(&records[0]))
    }

    pub fn wait_until_ready(
        &self,
        number: u64,
        limit: Option<Duration>,
    ) -> Result<Readiness, Error> {
        self.voice.speaks(|| {
            let job = self.record(number)?.job;
            let ready = job.ready.clone().ok_or_else(|| {
                let message = format!("nothing was said about when run {number} is ready");
                Error::usage(message)
            })?;
            let millis = |limit: Duration| (limit.as_millis() as u64).max(1);
            let watch = Watch::new(background::Ready {
                timeout_ms: limit.map_or(0, millis),
                ..ready
            })?;
            let begun = watch.begin(&job)?;
            Ok(Readiness {
                state: match begun.beginning {
                    Beginning::Runs => ReadyState::Ready,
                    Beginning::NotReady => ReadyState::NotReady,
                    Beginning::Ended => ReadyState::Ended,
                },
                run: Run::of(&begun.record),
                waited_ms: begun.waited.as_millis() as u64,
                last_answer: begun.last_answer,
            })
        })
    }

    pub fn stop(&self, number: u64, grace: Duration) -> Result<Run, Error> {
        let records = vec![self.record(number)?];
        let stopped = self
            .voice
            .speaks(|| background::stop(records, grace, &self.session))?;
        Ok(Run::of(&stopped[0].record))
    }

    pub fn text(&self, number: u64, max_chars: usize) -> Result<String, Error> {
        self.voice.speaks(|| {
            let target = self.target(number)?;
            let text = target.render(max_chars);
            text.map_err(|error| jobs::cannot_read(&target, &error))
        })
    }

    fn target(&self, number: u64) -> Result<Target, Error> {
        let record = self.record(number)?;
        Ok(Target {
            command: self.has_commands.then(|| record.job.script.source()),
            ..Target::new(&record.job, record.now())
        })
    }

    pub fn lines(&self, number: u64, lines: Lines, max_chars: usize) -> Result<String, Error> {
        self.voice.speaks(|| {
            let (mut log, part) = self.part(number, lines)?;
            log.target.command = log.target.command.take().filter(|_| self.has_commands);
            excerpt::text(&mut log, part, max_chars)
        })
    }

    pub fn printed(
        &self,
        number: u64,
        lines: Option<Lines>,
        max_chars: usize,
    ) -> Result<Printed, Error> {
        self.voice.speaks(|| {
            let is_whole = lines.is_none();
            let last = Lines::Last(RUNNING_LINES);
            let (mut log, part) = self.part(number, lines.unwrap_or(last))?;
            let (target, extent) = (&log.target, &log.extent);
            let is_open = target.is_open();
            let shown = (part.lines.0.max(extent.first), part.lines.1);
            let body = match is_whole && !is_open {
                true => Ok(target.body(max_chars, |_| 0)),
                false if is_whole => target.last_lines(&mut log.files, max_chars, extent),
                false => {
                    let body = target.lines(&mut log.files, shown, part.keep, max_chars);
                    body.map(|body| Body {
                        total_lines: part.total,
                        ..body
                    })
                }
            };
            let body = body.map_err(|error| jobs::cannot_read(target, &error))?;
            let rest = match (body.gap(), body.cut_line) {
                _ if !body.is_truncated => None,
                (Some((start, _)), _) if part.goes_on => Some(format!(":{start}-")),
                (Some((start, end)), _) => Some(format!(":{start}-{end}")),
                (None, Some(line)) => Some(format!(":{line} --raw")),
                (None, None) => Some(" --raw".to_owned()),
            };
            let range = match is_whole {
                true => None,
                false => Some(excerpt::shown_lines(&body, shown)),
            };
            let range = range.filter(|(start, end)| start <= end);
            let record = self.record(number)?;
            Ok(Printed {
                run: Run {
                    status: target.outcome.status,
                    exit_code: target.outcome.code(),
                    mismatch: target.mismatch(),
                    signal: target.outcome.signal.clone(),
                    duration_ms: target.outcome.duration_ms,
                    ..Run::of(&record)
                },
                truncated: body.is_truncated,
                more: rest.map(|rest| voice::command("log", number, &rest)),
                omitted_lines: body.omitted_lines(),
                start: range.map(|(start, _)| start),
                end: range.map(|(_, end)| end),
                total_lines: body.total_lines,
                first_line: extent.first,
                next_line: is_open.then_some(extent.last + 1),
                unfinished: extent.unfinished.clone().filter(|_| is_open),
                error_lines: body.error_lines,
                error_lines_shown: body.error_lines_shown,
                failed_tests: body.failed_tests,
                failed_tests_unlisted: body.unlisted,
                reasons_left_out: body.reasons_left_out,
                masked_failures: target.outcome.masked_failures.clone(),
                notes: target.notes_in_json(&body),
                output: body.text,
            })
        })
    }

    pub fn count_lines(&self, number: u64) -> Result<usize, Error> {
        self.voice
            .speaks(|| Ok(self.part(number, Lines::Last(1))?.1.total))
    }

    fn part(&self, number: u64, lines: Lines) -> Result<(jobs::Log, jobs::Part), Error> {
        self.record(number)?;
        let (range, tail) = match lines {
            Lines::Range(start, end) => (Some((start, end.unwrap_or(usize::MAX))), None),
            Lines::Last(count) => (None, Some(count)),
        };
        if range.is_some_and(|(start, end)| start == 0 || start > end) || tail == Some(0) {
            return Err(Error::usage("these are no lines"));
        }
        let which = Which {
            run: Some(Id::Number(number)),
            lines: range,
        };
        let log = jobs::log(&self.session, &which, tail)?;
        let part = log.part.expect("lines were asked for");
        Ok((log, part))
    }

    pub fn raw(
        &self,
        number: u64,
        lines: Option<Lines>,
        to: &mut impl Write,
    ) -> Result<u64, Error> {
        self.voice.speaks(|| {
            let (log, lines) = match lines {
                Some(lines) => {
                    let (log, part) = self.part(number, lines)?;
                    (log, part.lines)
                }
                None => (self.part(number, Lines::Last(1))?.0, (1, usize::MAX)),
            };
            let mut problem = None;
            let written = excerpt::raw(log.files, &log.target.secrets, lines, |bytes| {
                if problem.is_none() {
                    problem = to.write_all(bytes).err();
                }
            });
            let written = written.map_err(|error| jobs::cannot_read(&log.target, &error))?;
            match problem {
                Some(error) => Err(Error::io(format!("cannot write the log: {error}"))),
                None => Ok(written),
            }
        })
    }
}
