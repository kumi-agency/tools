use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use ash::embed::{Command, Host, ReadyState, Run};
use ash::output;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::files;
use crate::model::{Error, ErrorCode, VERSION, exit};
use crate::names;
use crate::request::{self, Answer, Caller, Context, Form, Job, Lines, Origin};
use crate::sync;

const DEFAULT_MAX_CHARS: usize = 8000;
const RANGE_MAX_CHARS: usize = 30_000;
const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const SWEEP_EVERY: Duration = Duration::from_secs(3600);
const PATIENCE: Duration = Duration::from_secs(5);
const LISTED: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    schema: u32,
    pub request: String,
    pub caller: Caller,
    pub name: Option<String>,
    pub version: String,
    pub run: Option<u64>,
}

pub struct Known {
    pub run: Run,
    pub entry: Option<Entry>,
}

impl Known {
    fn is_of(&self, caller: &Caller) -> bool {
        let entry = self.entry.as_ref();
        entry.is_some_and(|entry| entry.caller.is_same(caller))
    }

    fn title(&self) -> String {
        let name = self.entry.as_ref().and_then(|entry| entry.name.as_ref());
        let name = name.map(|name| format!("{name} "));
        format!("{}#{}", name.unwrap_or_default(), self.run.number)
    }

    fn owner(&self) -> String {
        let entry = self.entry.as_ref();
        entry.map_or("an unknown session".to_owned(), |entry| {
            entry.caller.to_string()
        })
    }
}

pub struct Jobs {
    context: Context,
    state: PathBuf,
    host: Host,
}

impl Jobs {
    pub fn open(context: Context) -> Result<Self, Error> {
        let state = files::state()?;
        files::private_folder(&state.join("requests"))?;
        let words = context.words.join(" ");
        let node = context.node.clone();
        let host = Host::open(&state, "arc", move |hint| {
            format!("{words} {} {node}#{}{}", hint.verb, hint.run, hint.rest)
        })?;
        let jobs = Self {
            context,
            state,
            host,
        };
        jobs.sweep_if_due();
        Ok(jobs)
    }

    fn entry_file(&self, request: &str) -> PathBuf {
        self.state.join("requests").join(format!("{request}.json"))
    }

    fn script_folder(&self, request: &str) -> PathBuf {
        self.state.join("scripts").join(request)
    }

    fn entry(&self, request: &str) -> Result<Option<Entry>, Error> {
        let is_valid = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if request.is_empty() || !request.chars().all(is_valid) {
            return Err(Error::usage("this is no ID of a request"));
        }
        files::load_known(&self.entry_file(request))
    }

    fn names(&self) -> Result<BTreeMap<String, String>, Error> {
        Ok(files::load(&self.state.join("names.json"))?.unwrap_or_default())
    }

    fn known(&self, run: Run) -> Known {
        let request = run.tag.as_ref();
        let entry = request.and_then(|request| self.entry(request).ok().flatten());
        Known { run, entry }
    }

    fn all(&self) -> Result<Vec<Known>, Error> {
        let runs = self.host.runs()?.into_iter();
        Ok(runs.map(|run| self.known(run)).collect())
    }

    fn run_of(&self, entry: &Entry) -> Result<Option<u64>, Error> {
        if entry.run.is_some() {
            return Ok(entry.run);
        }
        let is_it = |run: &Run| run.tag.as_ref() == Some(&entry.request);
        let run = self.host.runs()?.into_iter().find(is_it);
        Ok(run.map(|run| run.number))
    }

    fn find(&self, job: &Job) -> Result<Known, Error> {
        let node = &self.context.node;
        let missing = |message: String| Err(Error::new(ErrorCode::NotFound, message));
        let number = match job {
            Job::Number(number) => *number,
            Job::Name(name) => {
                let request = self.names()?.remove(name);
                let entry = request.and_then(|request| self.entry(&request).transpose());
                let run = entry.transpose()?.map(|entry| self.run_of(&entry));
                match run.transpose()?.flatten() {
                    Some(number) => number,
                    None => return missing(format!("{node} has no job '{name}'")),
                }
            }
            Job::Request(request) => {
                let run = self.entry(request)?.map(|entry| self.run_of(&entry));
                match run.transpose()?.flatten() {
                    Some(number) => number,
                    None => {
                        return missing(format!(
                            "{node} does not know this request, so the command was not started"
                        ));
                    }
                }
            }
        };
        let run = self.host.run(number).map_err(|error| {
            if error.code != ash::embed::ErrorCode::NotFound {
                return Error::from(error);
            }
            let runs = self.host.runs().unwrap_or_default();
            let latest = runs.first().map(|run| run.number);
            let latest = latest.map_or("there is none yet".to_owned(), |latest| {
                format!("the latest is #{latest}")
            });
            Error::new(
                ErrorCode::NotFound,
                format!("{node} has no job #{number}; {latest}"),
            )
        })?;
        Ok(self.known(run))
    }

    pub fn number(&self, job: &Job) -> Result<u64, Error> {
        Ok(self.find(job)?.run.number)
    }

    pub fn start(&self, wanted: &request::Run) -> Result<u64, Error> {
        let _lock = files::lock(&self.state.join("start.lock"), true)?;
        if let Some(entry) = self.entry(&wanted.request)? {
            return self.started_before(&entry);
        }
        let mut names = self.names()?;
        if let Some(name) = &wanted.name {
            self.check_name(name)?;
        }
        names::check_are_free(&self.context)?;
        let dir = self.directory(wanted.dir.as_deref())?;
        self.check_origin(&dir, &wanted.origins)?;
        let mut command = match &wanted.form {
            Form::Program(words) => {
                let words: Vec<_> = words.iter().map(|word| word.0.clone()).collect();
                Command::program(&dir, &words)
            }
            Form::Line(line) => Command::line(&dir, line),
            Form::Shell(text) => Command::shell(&dir, text),
            Form::Script(script) => {
                let folder = self.script_folder(&wanted.request);
                Command::program(&dir, &script.write(&folder)?)
            }
        };
        let input = wanted.input.as_ref();
        command.input = input.map(|input| input.as_bytes().to_vec());
        command.label = Some(self.context.node.clone());
        command.time_limit = wanted.time_limit_ms.map(Duration::from_millis);
        let home = wanted.env.get("HOME");
        command.env = home
            .map(|home| ("HOME".to_owned(), home.into()))
            .into_iter()
            .collect();
        command.tag = Some(wanted.request.clone());
        command.env_files = self.env_files(&wanted.env_files)?;
        command.allows_failures = wanted.allows_failures;
        command.ready = wanted.ready.clone().map(|ready| ash::embed::Ready {
            port: ready.port,
            http: ready.http,
            pattern: ready.pattern,
        });

        checkpoint("before");
        let mut entry = Entry {
            schema: files::FORMAT,
            request: wanted.request.clone(),
            caller: self.context.caller.clone(),
            name: wanted.name.clone(),
            version: VERSION.to_owned(),
            run: None,
        };
        let file = self.entry_file(&entry.request);
        files::save(&file, &entry)?;
        checkpoint("registered");
        let run = self.host.start(command).inspect_err(|_| {
            let _ = fs::remove_file(&file);
            let _ = fs::remove_dir_all(self.script_folder(&wanted.request));
        })?;
        checkpoint("started");
        entry.run = Some(run.number);
        let _ = files::save(&file, &entry);
        if let Some(name) = &wanted.name {
            names.insert(name.clone(), entry.request);
            let _ = files::save(&self.state.join("names.json"), &names);
        }
        checkpoint("noted");
        Ok(run.number)
    }

    fn env_files(&self, given: &[String]) -> Result<Vec<PathBuf>, Error> {
        let home = files::home()?;
        let workdir = files::expand(self.context.workdir.as_ref(), &home, &home);
        let whole = |given: &String| files::expand(given.as_ref(), &home, &workdir);
        Ok(given.iter().map(whole).collect())
    }

    fn started_before(&self, entry: &Entry) -> Result<u64, Error> {
        let start = Instant::now();
        loop {
            if let Some(run) = self.run_of(entry)? {
                return Ok(run);
            }
            if start.elapsed() > PATIENCE {
                let message = "the runner was killed while it started this command, and there is \
                               no job of it; to run it, call arc again";
                return Err(Error::new(ErrorCode::NotFound, message));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn check_name(&self, name: &str) -> Result<(), Error> {
        let known = match self.find(&Job::Name(name.to_owned())) {
            Ok(known) => known,
            Err(error) if error.code == ErrorCode::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if !known.run.is_running() {
            return Ok(());
        }
        let Context {
            node,
            words,
            caller,
            ..
        } = &self.context;
        let words = words.join(" ");
        let (whose, force) = match known.is_of(caller) {
            true => (String::new(), ""),
            false => (format!(", started by {}", known.owner()), " --force"),
        };
        let message = format!(
            "{name} still runs on {node} as #{}{whose}\nto stop it: {words} stop \
             {node}:{name}{force}",
            known.run.number
        );
        Err(Error::new(ErrorCode::Running, message))
    }

    fn check_origin(&self, dir: &Path, origins: &[Origin]) -> Result<(), Error> {
        let client = &self.context.caller.client;
        let Some((origin, source)) = sync::replaced(dir, origins, client)? else {
            return Ok(());
        };
        let other = match &origin.own_place {
            Some(push) => format!("{push}, and run with -C @"),
            None => "push into another directory, and run there".to_owned(),
        };
        let message = format!(
            "the files in {} are not from your last push any more, but from {} on {}\nto put yours \
             there again: {} --force\nto keep both: {other}\nto run it all the same: --any-source",
            origin.dir, source.path, source.host, origin.push,
        );
        Err(Error::new(ErrorCode::Conflict, message))
    }

    fn directory(&self, given: Option<&str>) -> Result<PathBuf, Error> {
        let home = files::home()?;
        let workdir = files::expand(self.context.workdir.as_ref(), &home, &home);
        let dir = files::expand(given.unwrap_or_default().as_ref(), &home, &workdir);
        match dir.is_dir() {
            true => Ok(dir),
            false => {
                let shown = match given {
                    Some(given) if Path::new(given).is_relative() => {
                        format!("{given} (in {})", workdir.display())
                    }
                    _ => dir.display().to_string(),
                };
                Err(files::missing_directory(&dir, &shown))
            }
        }
    }

    pub fn wait(
        &self,
        number: u64,
        limit: Option<Duration>,
        has_command: bool,
    ) -> Result<Answer, Error> {
        let run = self.host.wait(number, limit)?;
        self.show(run, None, has_command)
    }

    pub fn wait_until_ready(&self, number: u64, limit: Duration) -> Result<Answer, Error> {
        let found = self.host.wait_until_ready(number, Some(limit))?;
        let (run, state) = (found.run, found.state);
        let waited = output::duration(found.waited_ms);
        let pid = run.pid.map_or(String::new(), |pid| format!(" (pid {pid})"));
        let mut answer = self.show(run, None, false)?;
        let (note, exit) = match state {
            ReadyState::Ready => (format!("ready after {waited}{pid}"), 0),
            ReadyState::NotReady => (format!("not ready after {waited}{pid}"), exit::RUNNING),
            ReadyState::Ended => (
                "ended before it was ready".to_owned(),
                match answer.exit {
                    0 => 1,
                    exit => exit,
                },
            ),
        };
        answer.exit = exit;
        let mut notes = vec![note];
        let last = found.last_answer.filter(|_| state != ReadyState::Ready);
        notes.extend(last.map(|last| format!("the last answer: {last}")));
        if self.context.is_json {
            answer.data["ready"] = json!(state == ReadyState::Ready);
            answer.data["waited_ms"] = json!(found.waited_ms);
            answer.data["last_answer"] = json!(notes.get(1));
        } else {
            let (head, rest) = answer.text.split_once('\n').unwrap_or((&answer.text, ""));
            let notes: String = notes.iter().map(|note| format!("[arc] {note}\n")).collect();
            answer.text = format!("{head}\n{notes}{rest}");
        }
        Ok(answer)
    }

    fn show(
        &self,
        run: Run,
        lines: Option<ash::embed::Lines>,
        has_command: bool,
    ) -> Result<Answer, Error> {
        let number = run.number;
        let max = self.context.max_chars;
        if self.context.is_json {
            return self.json(number, lines);
        }
        let host = match has_command {
            true => &self.host,
            false => &self.host.clone().without_commands(),
        };
        let text = match lines {
            None => host.text(number, max.unwrap_or(DEFAULT_MAX_CHARS))?,
            Some(lines) => {
                let default = match lines {
                    ash::embed::Lines::Range(..) => RANGE_MAX_CHARS,
                    ash::embed::Lines::Last(_) => DEFAULT_MAX_CHARS,
                };
                host.lines(number, lines, max.unwrap_or(default))?
            }
        };
        Ok(Answer {
            text,
            exit: exit_code(&run),
            status: Some(run.status),
            ..Answer::default()
        })
    }

    fn json(&self, number: u64, lines: Option<ash::embed::Lines>) -> Result<Answer, Error> {
        let default = match lines {
            Some(ash::embed::Lines::Range(..)) => RANGE_MAX_CHARS,
            _ => DEFAULT_MAX_CHARS,
        };
        let max = self.context.max_chars.unwrap_or(default);
        let printed = self.host.printed(number, lines, max)?;
        let run = &printed.run;
        let known = self.known(run.clone());
        let mut data = json!({
            "node": self.context.node,
            "run": number,
            "job": known.entry.and_then(|entry| entry.name),
            "request": run.tag,
            "dir": run.dir,
            "status": run.status,
            "exit_code": run.exit_code,
            "signal": run.signal,
            "duration_ms": run.duration_ms,
            "output": printed.output,
            "truncated": printed.truncated,
            "omitted_lines": printed.omitted_lines,
            "error_lines": printed.error_lines,
            "error_lines_shown": printed.error_lines_shown,
        });
        let mut add = |name: &str, value: Value| {
            let is_empty = match &value {
                Value::Null => true,
                Value::Array(items) => items.is_empty(),
                Value::Number(number) => number.as_u64() == Some(0),
                _ => false,
            };
            if !is_empty {
                data[name] = value;
            }
        };
        add("failed_tests", printed.failed_tests.into());
        add(
            "failed_tests_unlisted",
            printed.failed_tests_unlisted.into(),
        );
        add("reasons_left_out", printed.reasons_left_out.into());
        add("start", printed.start.into());
        add("end", printed.end.into());
        add("next_line", printed.next_line.into());
        add("silent_ms", run.silent_ms.into());
        add("mismatch", json!(run.mismatch));
        add("masked_failures", json!(printed.masked_failures));
        add("notes", json!(printed.notes));
        let next = match run.is_running() {
            true => Some(format!(
                "{} wait {}#{number}",
                self.context.words.join(" "),
                self.context.node
            )),
            false => printed.more.clone(),
        };
        Ok(Answer {
            exit: exit_code(run),
            status: Some(run.status),
            data,
            is_truncated: printed.truncated,
            next: next.map(|next| next.split(' ').map(str::to_owned).collect()),
            ..Answer::default()
        })
    }

    pub fn log(&self, wanted: &request::Log) -> Result<Answer, Error> {
        let known = self.find(&wanted.job)?;
        let lines = wanted.lines.map(lines);
        let answer = self.show(known.run, lines, true)?;
        Ok(Answer { exit: 0, ..answer })
    }

    pub fn raw(
        &self,
        wanted: &request::Log,
        to: &mut impl std::io::Write,
    ) -> Result<Answer, Error> {
        let known = self.find(&wanted.job)?;
        self.host
            .raw(known.run.number, wanted.lines.map(lines), to)?;
        to.flush().map_err(|error| Error::io(error.to_string()))?;
        Ok(Answer::default())
    }

    pub fn stop(&self, wanted: &request::Stop) -> Result<Answer, Error> {
        let caller = &self.context.caller;
        let node = &self.context.node;
        let known: Vec<Known> = match wanted.jobs.is_empty() {
            true => {
                let is_own = |known: &Known| known.run.is_running() && known.is_of(caller);
                self.all()?.into_iter().filter(is_own).collect()
            }
            false => {
                let known = wanted.jobs.iter().map(|job| self.find(job));
                known.collect::<Result<_, _>>()?
            }
        };
        let is_foreign = |known: &&Known| known.run.is_running() && !known.is_of(caller);
        if let Some(foreign) = known.iter().find(is_foreign)
            && !wanted.is_forced
        {
            let message = format!(
                "{} belongs to {}, so nothing was stopped\nto stop it all the same: {} stop \
                 {node}#{} --force",
                foreign.title(),
                foreign.owner(),
                self.context.words.join(" "),
                foreign.run.number,
            );
            return Err(Error::new(ErrorCode::Owner, message));
        }
        let grace = Duration::from_millis(wanted.grace_ms);
        let stop = |known: &Known| self.host.stop(known.run.number, grace);
        let stopped: Vec<Result<Run, _>> = thread::scope(|scope| {
            let threads: Vec<_> = known
                .iter()
                .map(|known| scope.spawn(|| stop(known)))
                .collect();
            let results = threads.into_iter().map(|thread| thread.join());
            results.map(|result| result.expect("no panic")).collect()
        });
        let mut text = String::new();
        let mut data = Vec::new();
        for (known, run) in known.iter().zip(stopped) {
            let run = run?;
            let was_running = known.run.is_running();
            let title = known.title();
            let time = output::duration(run.duration_ms);
            text += &match (was_running, end(&run)) {
                (true, end) if end == "stopped" => {
                    format!("[{node}] stopped {title}, which ran for {time}\n")
                }
                (true, end) => format!("[{node}] {title} has ended: {end}\n"),
                (false, end) => format!("[{node}] {title} had already ended: {end}\n"),
            };
            data.push(json!({
                "node": node,
                "run": run.number,
                "job": known.entry.as_ref().and_then(|entry| entry.name.clone()),
                "status": run.status,
                "exit_code": run.exit_code,
                "was_running": was_running,
            }));
        }
        if text.is_empty() {
            text = format!("[{node}] nothing of this session runs\n");
        }
        Ok(Answer {
            text,
            data: data.into(),
            ..Answer::default()
        })
    }

    pub fn status(&self, wanted: &request::Status) -> Result<Answer, Error> {
        if let Some(job) = &wanted.job {
            return self.status_of(job);
        }
        let caller = &self.context.caller;
        let has_all = wanted.has_all_sessions;
        let known = self.all()?;
        let (running, ended): (Vec<&Known>, Vec<&Known>) =
            known.iter().partition(|known| known.run.is_running());
        let is_shown = |known: &&&Known| has_all || known.is_of(caller);
        let others = running.iter().filter(|known| !known.is_of(caller)).count();
        let shown: Vec<&Known> = running.iter().filter(is_shown).copied().collect();
        let recent: Vec<&Known> = ended
            .iter()
            .filter(is_shown)
            .take(LISTED)
            .copied()
            .collect();
        let item = |known: &Known| {
            let time = output::duration(known.run.duration_ms);
            let command = ard::budget::elide_middle(&known.run.command, 80).replace('\n', " ");
            let end = match known.run.is_running() {
                true => format!("running {time}"),
                false => format!("{} ({time})", end(&known.run)),
            };
            let whose = match known.is_of(caller) {
                true => String::new(),
                false => format!(" ({})", known.owner()),
            };
            format!("{} {end}{whose} {command}", known.title())
        };
        let list = |name: &str, known: &[&Known]| {
            let items = known.iter().map(|known| item(known));
            let mut names = std::iter::once(name).chain(std::iter::repeat(""));
            let line = |item: String| format!("  {:<8}{item}\n", names.next().unwrap_or(""));
            items.map(line).collect::<String>()
        };
        let mut text = list("jobs:", &shown) + &list("recent:", &recent);
        if others > 0 && !has_all {
            text += &format!("  others: {others} running in other sessions\n");
        }
        let row = |known: &&Known| {
            json!({
                "run": known.run.number,
                "job": known.entry.as_ref().and_then(|entry| entry.name.clone()),
                "command": known.run.command,
                "dir": known.run.dir,
                "status": known.run.status,
                "exit_code": known.run.exit_code,
                "duration_ms": known.run.duration_ms,
                "session": known.entry.as_ref().map(|entry| entry.caller.session.clone()),
                "host": known.entry.as_ref().map(|entry| entry.caller.host.clone()),
            })
        };
        Ok(Answer {
            text,
            data: json!({
                "jobs": shown.iter().map(row).collect::<Vec<_>>(),
                "recent": recent.iter().map(row).collect::<Vec<_>>(),
                "running_in_other_sessions": others,
            }),
            ..Answer::default()
        })
    }

    fn status_of(&self, job: &Job) -> Result<Answer, Error> {
        let known = self.find(job)?;
        let run = &known.run;
        let Context { node, words, .. } = &self.context;
        let words = words.join(" ");
        let time = output::duration(run.duration_ms);
        let mut text = format!("[{node}] {}: {} ({time})", known.title(), end(run));
        if let Some(pid) = run.pid {
            text += &format!(" pid {pid}");
        }
        if let Some(silent) = run.silent_ms.filter(|silent| *silent >= 1000) {
            text += &format!(", no output for {}", output::duration(silent));
        }
        text += &format!(
            "\n  command: {}\n  dir:     {}\n  session: {}\n  log:     {words} log {node}#{}\n",
            run.command,
            run.dir,
            known.owner(),
            run.number
        );
        let data = json!({
            "node": node,
            "run": run.number,
            "job": known.entry.as_ref().and_then(|entry| entry.name.clone()),
            "command": run.command,
            "dir": run.dir,
            "status": run.status,
            "exit_code": run.exit_code,
            "signal": run.signal,
            "pid": run.pid,
            "duration_ms": run.duration_ms,
            "silent_ms": run.silent_ms,
            "session": known.entry.as_ref().map(|entry| entry.caller.session.clone()),
            "host": known.entry.as_ref().map(|entry| entry.caller.host.clone()),
        });
        Ok(Answer {
            text,
            data,
            ..Answer::default()
        })
    }

    pub fn running_in(&self, dir: &Path) -> Vec<String> {
        let is_there =
            |known: &Known| known.run.is_running() && Path::new(&known.run.dir).starts_with(dir);
        let all = self.all().unwrap_or_default();
        all.into_iter()
            .filter(is_there)
            .map(|known| known.title())
            .collect()
    }

    pub fn uses(&self, version: &str) -> bool {
        let is_it = |known: Known| {
            known.run.is_running() && known.entry.is_none_or(|entry| entry.version == version)
        };
        self.all().map_or(true, |all| all.into_iter().any(is_it))
    }

    fn is_over(&self, path: &Path) -> bool {
        let entry = match files::load_known::<Entry>(path) {
            Ok(Some(entry)) => entry,
            Ok(None) => return false,
            Err(error) => return error.code != ErrorCode::State,
        };
        let run = match self.run_of(&entry) {
            Ok(Some(run)) => self.host.run(run),
            Ok(None) => return true,
            Err(_) => return false,
        };
        match run {
            Ok(run) => !run.is_running(),
            Err(error) => error.code == ash::embed::ErrorCode::NotFound,
        }
    }

    fn sweep_if_due(&self) {
        let mark = self.state.join("swept");
        if files::age(&mark).is_some_and(|age| age < SWEEP_EVERY) {
            return;
        }
        let _ = files::save(&mark, &SystemTime::now());
        let entries = fs::read_dir(self.state.join("requests"));
        for entry in entries.into_iter().flatten().flatten() {
            let path = entry.path();
            if files::age(&path).is_none_or(|age| age < KEPT) {
                continue;
            }
            if self.is_over(&path) {
                let _ = fs::remove_file(&path);
            }
        }
        let scripts = fs::read_dir(self.state.join("scripts"));
        for script in scripts.into_iter().flatten().flatten() {
            let request = script.file_name();
            let file = self.entry_file(&request.to_string_lossy());
            let is_old = files::age(&script.path()).is_some_and(|age| age > KEPT);
            if is_old && !file.exists() {
                let _ = fs::remove_dir_all(script.path());
            }
        }
        crate::installed::delete_old(|version| self.uses(version));
    }
}

pub fn checkpoint(name: &str) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Ok(file) = files::state().map(|state| state.join("kill-at")) else {
        return;
    };
    if fs::read_to_string(&file).is_ok_and(|wanted| wanted == name) {
        let _ = fs::remove_file(&file);
        ash::process::kill(ash::process::Identity::own());
    }
}

fn lines(lines: Lines) -> ash::embed::Lines {
    match lines {
        Lines::Range(start, end) => ash::embed::Lines::Range(start, end),
        Lines::Last(count) => ash::embed::Lines::Last(count),
    }
}

fn exit_code(run: &Run) -> i32 {
    match run.exit_code {
        _ if run.is_running() => exit::RUNNING,
        Some(code) if !(0..=255).contains(&code) => 1,
        Some(code) => code,
        None => exit::FAILURE,
    }
}

fn end(run: &Run) -> String {
    use ash::embed::Status;

    match (run.status, run.exit_code) {
        (Status::Exited, Some(code)) => format!("exit={code}"),
        (Status::Signaled, _) => format!("signal={}", run.signal.as_deref().unwrap_or("unknown")),
        (status, _) => {
            let name = serde_json::to_value(status).expect("it is a word");
            name.as_str().unwrap_or_default().replace('_', "-")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_of_the_first_version_are_known() {
        use crate::files::check_format;

        let run: Entry = check_format(include_str!("../tests/formats/early/request-run.json"));
        assert_eq!((run.name, run.run), (None, Some(1)));
        let service: Entry =
            check_format(include_str!("../tests/formats/early/request-service.json"));
        assert_eq!(
            (service.name.as_deref(), service.run),
            (Some("srv"), Some(2))
        );
        let unknown: Entry =
            check_format(include_str!("../tests/formats/early/request-unknown.json"));
        assert_eq!(unknown.run, None);
        let names: BTreeMap<String, String> =
            check_format(include_str!("../tests/formats/early/names.json"));
        assert_eq!(names["srv"], service.request);
    }
}
