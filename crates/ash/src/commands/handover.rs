use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ard::config::OnInvalid;
use ard::{diff, notes};
use ash::config::{Config, variable};
use ash::errors;
use ash::fold::plural;
use ash::model::Error;
use ash::output::{self, Target};
use ash::protocol::Status;
use ash::record::Record;
use ash::rerun;
use ash::session::{Session, State, Words, now_ms, workspace};
use ash::targets::whole_path;
use ash::text::ash;
use serde::{Deserialize, Serialize};

use super::{Context, Response};
use crate::cli::HandoverArgs;

const MAX_WORDS: usize = 2000;
const MAX_CHARS: usize = 6000;
const MAX_WORKSPACES: usize = 4;
const MAX_LOOKED_AT: usize = 12;
const MAX_RUNS: usize = 200;
const MAX_CHECKS: usize = 4;
const MAX_FILES: usize = 20;
const MAX_FAILED: usize = 5;
const MAX_NEWER: usize = 3;
const COMMAND: usize = 100;

#[derive(Deserialize)]
struct Hook {
    hook_event_name: String,
    session_id: Option<String>,
    cwd: Option<PathBuf>,
}

#[derive(Serialize)]
struct HandoverData {
    session: String,
    words: Option<Words>,
    workspaces: Vec<Workspace>,
    checks: Vec<Check>,
    jobs: Vec<Job>,
    slots: Vec<Slot>,
    notes: Vec<Note>,
    outdated_notes: usize,
}

#[derive(Serialize)]
struct Workspace {
    dir: String,
    total_files: usize,
    added: usize,
    removed: usize,
    files: Vec<File>,
}

#[derive(Serialize)]
struct File {
    path: String,
    status: &'static str,
    added: Option<usize>,
    removed: Option<usize>,
    #[serde(skip)]
    changed_at: Option<u64>,
}

#[derive(Serialize)]
struct Check {
    run: u64,
    dir: String,
    command: String,
    status: Status,
    exit_code: Option<i32>,
    ended_at_ms: u64,
    result: Option<String>,
    failed_tests: Vec<String>,
    changed_since: Vec<String>,
    #[serde(skip)]
    line: String,
}

#[derive(Serialize)]
struct Job {
    run: u64,
    job: String,
    #[serde(skip)]
    line: String,
}

#[derive(Serialize)]
struct Slot {
    name: String,
    dir: String,
}

#[derive(Serialize)]
struct Note {
    id: String,
    path: String,
    start: Option<usize>,
    symbol: Option<String>,
    text: String,
}

pub fn handover(mut context: Context, args: HandoverArgs) -> Result<Response, Error> {
    if args.hook {
        return hook(&mut context);
    }
    let Some(text) = args.text else {
        return show(&context);
    };
    let text = match text.as_str() {
        "-" => {
            let mut input = String::new();
            let mut stdin = std::io::stdin().take(4 * MAX_WORDS as u64 + 1);
            stdin
                .read_to_string(&mut input)
                .map_err(|error| Error::usage(format!("cannot read standard input: {error}")))?;
            input
        }
        _ => text,
    };
    let text = text.trim().to_owned();
    let length = text.chars().count();
    if length > MAX_WORDS {
        return Err(Error::usage(format!(
            "the text has {length} characters, and at most {MAX_WORDS} are kept"
        )));
    }
    let session = context.session()?;
    let words = (!text.is_empty()).then(|| Words {
        text,
        written_at_ms: now_ms(),
        before_run: 0,
    });
    session.update(|state| {
        state.words = words.map(|words| Words {
            before_run: state.next_run,
            ..words
        });
        Ok(())
    })?;
    let done = if length == 0 { "forgotten" } else { "kept" };
    let text = format!("[ash] {done} for {}\n", ash("handover"));
    Ok(context.respond("handover", serde_json::json!({"kept": length > 0}), text))
}

fn hook(context: &mut Context) -> Result<Response, Error> {
    let mut input = String::new();
    let read = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    let hook: Hook = read
        .map_err(serde_json::Error::io)
        .and_then(|_| serde_json::from_str(&input))
        .map_err(|error| Error::usage(format!("--hook reads the input of a hook: {error}")))?;
    if let Some(dir) = hook.cwd.filter(|dir| dir.is_dir()) {
        let _ = std::env::set_current_dir(&dir);
        context.current = dir;
    }
    if context.session.is_none() && variable("ASH_SESSION").is_none_or(|id| id.is_empty()) {
        context.session = hook.session_id.map(|id| Session::id_of_host(&id));
    }
    match hook.hook_event_name.as_str() {
        "SessionStart" => show(context).map(|response| match response.exit {
            0 if response.printed == Some(0) => Response::said(String::new()),
            _ => Response {
                printed: None,
                ..response
            },
        }),
        _ => Ok(Response::said(String::new())),
    }
}

fn show(context: &Context) -> Result<Response, Error> {
    let config = Config::resolve(&context.limits, variable)?;
    let max = context
        .limits
        .max_chars
        .map_or(MAX_CHARS, |_| config.max_chars);
    let session = context.session()?;
    let state = session.state()?;
    let workspaces = workspaces(context, &session, &state);
    let checks = checks(&session, &state, &workspaces);
    let jobs = jobs(&session, &state);
    let (notes, outdated_notes) = notes(&session, &context.current);
    let slots = state.slots.iter().map(|(name, slot)| Slot {
        name: name.clone(),
        dir: slot.dir.shown().into_owned(),
    });
    let data = HandoverData {
        slots: slots.collect(),
        words: state.words.clone(),
        workspaces,
        checks,
        jobs,
        notes,
        outdated_notes,
        session: session.id,
    };
    let text = data.text(&state, max);
    let is_empty = data.is_empty();
    let mut response = context.respond("handover", data, text);
    if is_empty && !context.is_json {
        response.printed = Some(0);
    }
    Ok(response)
}

fn limits() -> Option<ard::config::Config> {
    let none = ard::config::Overrides::default();
    ard::config::Config::resolve(&none, OnInvalid::UseDefault, |_| None).ok()
}

fn workspaces(context: &Context, session: &Session, state: &State) -> Vec<Workspace> {
    let records = session.records().take(MAX_RUNS);
    let records = records.take_while(|record| record.job.run >= state.first_run);
    let of_runs = records.map(|record| record.job.place.dir.as_path().to_owned());
    let of_slots = state
        .slots
        .values()
        .map(|slot| slot.dir.as_path().to_owned());
    let below = match workspace(&context.current) {
        Some(_) => Vec::new(),
        None => below(&context.current),
    };
    let dirs = std::iter::once(context.current.clone());
    let dirs = dirs.chain(of_slots).chain(of_runs).chain(below);
    let mut tops: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        if let Some(top) = workspace(&dir)
            && !tops.iter().any(|other| other == top)
        {
            tops.push(top.to_owned());
        }
    }
    let tops = tops.into_iter().take(MAX_LOOKED_AT);
    let changed = tops.filter_map(|top| changes(context, &top));
    changed.take(MAX_WORKSPACES).collect()
}

fn below(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<PathBuf> = entries
        .map(|entry| entry.path())
        .filter(|path| workspace(path) == Some(path))
        .collect();
    found.sort();
    found
}

fn changes(context: &Context, top: &Path) -> Option<Workspace> {
    let query = diff::Query {
        request: diff::Request {
            args: vec![top.into()],
            ..diff::Request::default()
        },
        stat: true,
        is_json: true,
        ..diff::Query::default()
    };
    let limits = limits()?;
    let data = diff::diff(&query, &limits).ok()?.data;
    if data.total_files == 0 {
        return None;
    }
    let files = data.files.into_iter().map(|file| {
        let path = context.current.join(&file.path);
        let inside = path.strip_prefix(top).ok();
        let inside = inside.map(|path| path.display().to_string());
        let changed = path.metadata().and_then(|found| found.modified()).ok();
        let changed = changed.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        File {
            changed_at: changed.map(|time| time.as_millis() as u64),
            path: inside.unwrap_or(file.path),
            status: file.status,
            added: file.added,
            removed: file.removed,
        }
    });
    Some(Workspace {
        dir: top.display().to_string(),
        total_files: data.total_files,
        added: data.added,
        removed: data.removed,
        files: files.collect(),
    })
}

fn ago(then: u64) -> String {
    match now_ms().saturating_sub(then) / 1000 {
        0..60 => "just now".to_owned(),
        seconds => format!("{} ago", output::duration(seconds / 60 * 60_000)),
    }
}

fn checks(session: &Session, state: &State, workspaces: &[Workspace]) -> Vec<Check> {
    let mut records = rerun::latest(session, state, MAX_CHECKS);
    records.sort_by_key(|record| std::cmp::Reverse(record.job.run));
    records
        .into_iter()
        .map(|record| check(&record, workspaces))
        .collect()
}

fn check(record: &Record, workspaces: &[Workspace]) -> Check {
    let target = Target::new(&record.job, record.now());
    let command = target
        .secrets
        .hide(&record.job.script.source())
        .replace('\n', " ");
    let command = ard::budget::elide_middle(&command, COMMAND).into_owned();
    let dir = record.job.place.dir.as_path();
    let ended = record.started_at + target.outcome.duration_ms;
    let top = workspace(dir).map(|top| top.display().to_string());
    let files = workspaces
        .iter()
        .filter(|one| Some(&one.dir) == top.as_ref());
    let newer = files.flat_map(|one| &one.files);
    let newer = newer.filter(|file| file.changed_at.is_some_and(|time| time > ended));
    let newer: Vec<String> = newer.map(|file| file.path.clone()).collect();
    let failed = match target.outcome.is_ok() || target.is_open() {
        true => Vec::new(),
        false => {
            let found = errors::find(record.job.log.as_path(), dir).unwrap_or_default();
            let names = found.failed_tests.into_iter().map(|test| test.name);
            names
                .map(|name| target.secrets.hide(&name).into_owned())
                .collect()
        }
    };
    let mut line = format!(
        "#{} {} {} {command}, {}",
        target.run,
        target.label,
        target.end(),
        ago(ended)
    );
    let result = rerun::result(record).filter(|_| !target.is_open());
    let result = result.map(|text| target.secrets.hide(&text).into_owned());
    if let Some(result) = &result {
        line += &format!(": {result}");
    }
    if !failed.is_empty() {
        let more = failed.len().saturating_sub(MAX_FAILED);
        let shown = failed.iter().take(MAX_FAILED).cloned().collect::<Vec<_>>();
        line += &format!("; failed: {}", shown.join(", "));
        if more > 0 {
            line += &format!(", and {more} more");
        }
    }
    if !target.outcome.is_ok() && !target.is_open() {
        line += &format!(" ({})", ash(&format!("log {}", target.run)));
    }
    if !newer.is_empty() {
        let more = newer.len().saturating_sub(MAX_NEWER);
        let shown = newer.iter().take(MAX_NEWER).cloned().collect::<Vec<_>>();
        line += &format!("; OUT OF DATE, changed since: {}", shown.join(", "));
        if more > 0 {
            line += &format!(", and {more} more");
        }
    }
    Check {
        run: target.run,
        dir: target.dir.clone(),
        command,
        status: target.outcome.status,
        exit_code: target.outcome.exit_code,
        ended_at_ms: ended,
        result,
        failed_tests: failed,
        changed_since: newer,
        line,
    }
}

fn jobs(session: &Session, state: &State) -> Vec<Job> {
    let records = session.records();
    let records = records.take_while(|record| record.job.run >= state.first_run);
    let open = records.filter(Record::is_open);
    open.map(|record| {
        let target = Target::new(&record.job, record.now());
        let command = target
            .secrets
            .hide(&record.job.script.source())
            .replace('\n', " ");
        let command = ard::budget::elide_middle(&command, COMMAND);
        let time = output::duration(target.outcome.duration_ms);
        Job {
            run: record.job.run,
            job: record.job.name.clone().unwrap_or_default(),
            line: format!("{} running {time}: {command}", record.title()),
        }
    })
    .collect()
}

fn notes(session: &Session, current: &Path) -> (Vec<Note>, usize) {
    let query = notes::Query {
        sessions: vec![session.id.clone()],
        ..notes::Query::default()
    };
    let list = limits().and_then(|limits| notes::list(&query, &limits).ok());
    let Some(list) = list else {
        return (Vec::new(), 0);
    };
    let here = whole_path(current).unwrap_or_default();
    let mut found = Vec::new();
    let mut outdated = 0;
    for one in list.all_notes() {
        if one.state.is_outdated() {
            outdated += 1;
            continue;
        }
        let path = Path::new(&one.root).join(&one.path);
        let path = path.strip_prefix(&here).unwrap_or(&path);
        found.push(Note {
            path: path.display().to_string(),
            id: one.id,
            start: one.start,
            symbol: one.symbol,
            text: one.text,
        });
    }
    (found, outdated)
}

impl HandoverData {
    fn is_empty(&self) -> bool {
        self.words.is_none()
            && self.workspaces.is_empty()
            && self.checks.is_empty()
            && self.jobs.is_empty()
            && self.slots.is_empty()
            && self.notes.is_empty()
            && self.outdated_notes == 0
    }

    fn named(&self, path: &str) -> String {
        let of = |slot: &&Slot| {
            let rest = path.strip_prefix(&*slot.dir)?;
            let is_below = rest.is_empty() || rest.starts_with(['/', '\\']);
            is_below.then(|| format!("@{}{}", slot.name, rest.replacen('\\', "/", 1)))
        };
        let slots = self.slots.iter();
        let slots = slots.filter(|slot| of(slot).is_some());
        let nearest = slots.max_by_key(|slot| slot.dir.len());
        nearest
            .and_then(|slot| of(&slot))
            .unwrap_or_else(|| path.to_owned())
    }

    fn text(&self, state: &State, max: usize) -> String {
        if self.is_empty() {
            return "[ash] nothing to hand over: no change, run, job or note\n".to_owned();
        }
        let mut lines = vec![
            "[ash] where the work stands, read just now; it wins over anything older".to_owned(),
        ];
        if let Some(words) = &self.words {
            let runs = state.next_run.saturating_sub(words.before_run);
            let since = match runs {
                0 => String::new(),
                runs => format!(", before the last {}", plural(runs as usize, "run")),
            };
            lines.push(format!(
                "next, as you wrote {}{since}: {}",
                ago(words.written_at_ms),
                words.text
            ));
        }
        for one in &self.workspaces {
            let Workspace {
                dir,
                added,
                removed,
                ..
            } = one;
            let files = plural(one.total_files, "file");
            let dir = self.named(dir);
            lines.push(format!("changed in {dir}: {files}, +{added} -{removed}"));
            for file in one.files.iter().take(MAX_FILES) {
                let counts = match (file.added, file.removed) {
                    (Some(added), Some(removed)) => format!(" +{added} -{removed}"),
                    _ => String::new(),
                };
                let status = match file.status {
                    "modified" => String::new(),
                    status => format!(" {status}"),
                };
                lines.push(format!("  {}{counts}{status}", file.path));
            }
            if let Some(more @ 1..) = one.total_files.checked_sub(MAX_FILES.min(one.files.len())) {
                lines.push(format!("  and {}", plural(more, "more file")));
            }
        }
        lines.extend(
            self.checks
                .iter()
                .map(|check| format!("last check: {}", check.line)),
        );
        lines.extend(self.jobs.iter().map(|job| format!("job: {}", job.line)));
        let names = self
            .slots
            .iter()
            .map(|slot| format!("@{} {}", slot.name, slot.dir));
        let names: Vec<String> = names.collect();
        if !names.is_empty() {
            lines.push(format!("names: {}", names.join(" | ")));
        }
        if self.outdated_notes > 0 {
            let count = plural(self.outdated_notes, "note");
            lines.push(format!(
                "{count} about code that has changed: ard note list"
            ));
        }
        let noted = self.notes.iter().map(|note| {
            let line = note.start.map_or(String::new(), |line| format!(":{line}"));
            let symbol = note.symbol.as_ref();
            let symbol = symbol.map_or(String::new(), |name| format!(" {name}"));
            format!(
                "note {}{line}{symbol}: {}",
                self.named(&note.path),
                note.text
            )
        });
        lines.extend(noted);
        let mut text = String::new();
        let mut left = max;
        let total = lines.len();
        for (index, line) in lines.into_iter().enumerate() {
            let length = line.chars().count() + 1;
            if length > left {
                text += &format!(
                    "{} left out; all: {}\n",
                    plural(total - index, "line"),
                    ash("handover --max-chars 30000")
                );
                break;
            }
            left -= length;
            text += &line;
            text.push('\n');
        }
        text
    }
}
