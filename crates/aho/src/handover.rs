use std::path::{Path, PathBuf};

use ard::config::OnInvalid;
use ard::session::Source;
use ard::{diff, notes};
use ash::errors;
use ash::fold::plural;
use ash::output::{self, Target};
use ash::protocol::Status;
use ash::record::Record;
use ash::rerun;
use ash::session::{Expired, Session, State, Words, now_ms, workspace};
use ash::targets::whole_path;
use ash::text::ash;
use ash::unresolved;
use serde::Serialize;

use crate::entries::{Entry, Handover, Kind, Store, shown};
use crate::evidence::{Judge, inside, modified_at};

pub const MAX_CHARS: usize = 6000;
const MAX_WORKSPACES: usize = 4;
const MAX_LOOKED_AT: usize = 12;
const MAX_RUNS: usize = 200;
const MAX_CHECKS: usize = 4;
const MAX_FILES: usize = 20;
const MAX_FAILED: usize = 5;
pub const MAX_NEWER: usize = 3;
const MAX_UNSOLVED: usize = 3;
const MAX_DONE: usize = 5;
const COMMAND: usize = 100;

#[derive(Serialize)]
pub struct Data {
    session: String,
    session_source: Source,
    written_at_ms: Option<u64>,
    entries: Vec<Entry>,
    changed_since: Vec<String>,
    runs_since: usize,
    other_session: Option<Other>,
    words: Option<Words>,
    expired: Option<Lost>,
    workspaces: Vec<Workspace>,
    checks: Vec<Check>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed_before: Vec<Check>,
    #[serde(skip)]
    has_more_failed_before: bool,
    jobs: Vec<Job>,
    slots: Vec<Slot>,
    notes: Vec<Note>,
    outdated_notes: usize,
    problems: Vec<String>,
}

#[derive(Serialize)]
struct Other {
    session: String,
    written_at_ms: u64,
}

#[derive(Serialize)]
struct Lost {
    after_ms: u64,
    stopped: Vec<String>,
    slots: Vec<Slot>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    doubt: Option<String>,
}

struct Known {
    session: Option<(Session, State)>,
    problem: Option<String>,
}

fn known(id: &str, current: &Path) -> Known {
    let session = Session::open(Some(id), current);
    let found = session.and_then(|session| {
        let state = session.state()?;
        Ok((session, state))
    });
    match found {
        Ok(session) => Known {
            session: Some(session),
            problem: None,
        },
        Err(error) => Known {
            session: None,
            problem: Some(format!("what ash knows cannot be read: {error}")),
        },
    }
}

pub fn read(session: ard::session::Session, current: &Path) -> Result<Data, ard::model::Error> {
    let store = Store::open()?;
    let kept = store.read(&session.id)?;
    let here = whole_path(current).unwrap_or_else(|_| current.to_owned());
    let has_entries = kept
        .as_ref()
        .is_some_and(|kept| kept.open().next().is_some());
    let other_session = match has_entries {
        true => None,
        false => store.latest_of(place(&here), &session.id),
    };
    let known = known(&session.id, current);
    let ash = known.session.as_ref();
    let workspaces = workspaces(current, ash);
    let (checks, (failed_before, has_more_failed_before)) = ash
        .map(|(session, state)| checks(session, state, &workspaces))
        .unwrap_or_default();
    let judge = Judge::new(current);
    let written_at_ms = kept.as_ref().map(|kept| kept.written_at_ms);
    let (changed_since, runs_since) = match written_at_ms.filter(|_| has_entries) {
        Some(written) => (
            changed_after(written, &workspaces, &here),
            ash.map_or(0, |(session, _)| runs_after(written, session)),
        ),
        None => Default::default(),
    };
    let slots = ash.map_or(Vec::new(), |(_, state)| {
        let slots = state.slots.iter();
        slots
            .map(|(name, slot)| Slot::new(name, &slot.dir.shown()))
            .collect()
    });
    let (notes, outdated_notes, mut problems) = notes(&session.id, &here, &judge);
    problems.extend(known.problem);
    Ok(Data {
        written_at_ms,
        entries: kept.map_or(Vec::new(), |kept: Handover| judged(kept.entries, &judge)),
        changed_since,
        runs_since,
        other_session: other_session.map(|(session, written_at_ms)| Other {
            session,
            written_at_ms,
        }),
        words: ash.and_then(|(_, state)| state.words.clone()),
        expired: ash
            .and_then(|(_, state)| state.expired.clone())
            .and_then(lost),
        jobs: ash.map_or(Vec::new(), |(session, state)| jobs(session, state)),
        workspaces,
        checks,
        failed_before,
        has_more_failed_before,
        slots,
        notes,
        outdated_notes,
        problems,
        session: session.id,
        session_source: session.source,
    })
}

fn judged(entries: Vec<Entry>, judge: &Judge) -> Vec<Entry> {
    let entries = entries.into_iter().map(|entry| Entry {
        doubt: judge.doubt_of(&entry),
        evidence: entry.evidence.clone().told(),
        ..entry
    });
    entries.collect()
}

pub fn place(dir: &Path) -> &Path {
    workspace(dir).unwrap_or(dir)
}

fn lost(expired: Expired) -> Option<Lost> {
    let slots = expired.slots.iter();
    let slots: Vec<Slot> = slots
        .map(|(name, dir)| Slot::new(name, &dir.shown()))
        .collect();
    let is_any = !expired.stopped.is_empty() || !slots.is_empty();
    is_any.then_some(Lost {
        after_ms: expired.ttl_ms,
        stopped: expired.stopped,
        slots,
    })
}

fn changed_after(time: u64, workspaces: &[Workspace], here: &Path) -> Vec<String> {
    let files = workspaces.iter().flat_map(|one| {
        let files = one.files.iter();
        files.map(move |file| (Path::new(&one.dir).join(&file.path), file.changed_at))
    });
    let newer = files.filter(|(_, changed)| changed.is_some_and(|changed| changed > time));
    newer.map(|(path, _)| relative(&path, here)).collect()
}

fn relative(path: &Path, here: &Path) -> String {
    let path = path.strip_prefix(here).unwrap_or(path);
    path.display().to_string()
}

fn runs_after(time: u64, session: &Session) -> usize {
    let records = session.records().take(MAX_RUNS);
    records
        .take_while(|record| record.started_at > time)
        .count()
}

fn limits() -> Option<ard::config::Config> {
    let none = ard::config::Overrides::default();
    ard::config::Config::resolve(&none, OnInvalid::UseDefault, |_| None).ok()
}

fn workspaces(current: &Path, ash: Option<&(Session, State)>) -> Vec<Workspace> {
    let of_runs = ash.into_iter().flat_map(|(session, state)| {
        let records = session.records().take(MAX_RUNS);
        let records = records.take_while(|record| record.job.run >= state.first_run);
        records.map(|record| record.job.place.dir.as_path().to_owned())
    });
    let slots = ash.into_iter().flat_map(|(_, state)| state.slots.values());
    let of_slots = slots.map(|slot| slot.dir.as_path().to_owned());
    let below = match workspace(current) {
        Some(_) => Vec::new(),
        None => below(current),
    };
    let dirs = std::iter::once(current.to_owned());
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
    let changed = tops.filter_map(|top| changes(current, &top));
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

fn changes(current: &Path, top: &Path) -> Option<Workspace> {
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
    let of =
        |count: fn(&diff::FileData) -> Option<usize>| data.files.iter().filter_map(count).sum();
    let (added, removed): (usize, usize) = (of(|file| file.added), of(|file| file.removed));
    let files = data.files.into_iter().map(|file| {
        let path = inside(current, top, &file.path);
        File {
            changed_at: modified_at(&top.join(&path)),
            path,
            status: file.status,
            added: file.added,
            removed: file.removed,
        }
    });
    Some(Workspace {
        dir: top.display().to_string(),
        total_files: data.total_files,
        added: data.added.max(added),
        removed: data.removed.max(removed),
        files: files.collect(),
    })
}

fn ago(then: u64) -> String {
    match now_ms().saturating_sub(then) / 1000 {
        0..60 => "just now".to_owned(),
        seconds => format!("{} ago", output::duration(seconds / 60 * 60_000)),
    }
}

fn checks(
    session: &Session,
    state: &State,
    workspaces: &[Workspace],
) -> (Vec<Check>, (Vec<Check>, bool)) {
    let mut records = rerun::latest(session, state, MAX_CHECKS);
    records.sort_by_key(|record| std::cmp::Reverse(record.job.run));
    let unsolved = records.iter().flat_map(|last| {
        let dir = &last.job.place.dir;
        let is_here = |record: &Record| record.job.place.dir == *dir;
        unresolved::tests(&[last.job.run], session, state, is_here)
    });
    let mut unsolved: Vec<Record> = unsolved.collect();
    unsolved.sort_by_key(|record| std::cmp::Reverse(record.job.run));
    let has_more = unsolved.len() > MAX_UNSOLVED;
    let unsolved = unsolved.iter().take(MAX_UNSOLVED);
    let unsolved = unsolved.map(|record| check(record, &[], true));
    let last = records
        .iter()
        .map(|record| check(record, workspaces, false));
    (last.collect(), (unsolved.collect(), has_more))
}

fn check(record: &Record, workspaces: &[Workspace], is_unsolved: bool) -> Check {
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
    let has_failed = is_unsolved || !(target.outcome.is_ok() || target.is_open());
    let failed = match has_failed {
        false => Vec::new(),
        true => {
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
        line += &format!("; failed: {}", first_of(&failed, MAX_FAILED));
    }
    if has_failed {
        let next = if is_unsolved { "again" } else { "log" };
        line += &format!(" ({})", ash(&format!("{next} {}", target.run)));
    }
    if !newer.is_empty() {
        let files = first_of(&newer, MAX_NEWER);
        line += &format!("; OUT OF DATE, changed since: {files}");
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

fn notes(session: &str, here: &Path, judge: &Judge) -> (Vec<Note>, usize, Vec<String>) {
    let query = notes::Query {
        sessions: vec![session.to_owned()],
        ..notes::Query::default()
    };
    let Some(limits) = limits() else {
        return Default::default();
    };
    let list = match notes::list(&query, &limits, judge) {
        Ok(list) => list,
        Err(error) => return (Vec::new(), 0, vec![error.message]),
    };
    let mut found = Vec::new();
    let mut outdated = 0;
    for one in list.all_notes() {
        if one.is_outdated && one.doubt.is_none() {
            outdated += 1;
            continue;
        }
        found.push(Note {
            path: relative(&Path::new(&one.root).join(&one.path), here),
            id: one.id,
            start: one.start.filter(|_| !one.is_of_file),
            symbol: one.symbol.filter(|_| !one.is_of_file),
            text: one.text,
            doubt: one.doubt,
        });
    }
    (found, outdated, list.errors().to_vec())
}

impl Slot {
    fn new(name: &str, dir: &str) -> Self {
        Self {
            name: name.to_owned(),
            dir: dir.to_owned(),
        }
    }
}

fn listed(slots: &[Slot]) -> String {
    let names = slots
        .iter()
        .map(|slot| format!("@{} {}", slot.name, slot.dir));
    names.collect::<Vec<_>>().join(" | ")
}

pub fn first_of(items: &[String], max: usize) -> String {
    let shown = items.iter().take(max).cloned().collect::<Vec<_>>();
    match items.len().saturating_sub(max) {
        0 => shown.join(", "),
        more => format!("{}, and {more} more", shown.join(", ")),
    }
}

pub fn entry_line(entry: &Entry) -> String {
    let id = format!("  {} ", entry.id);
    let text = shown(&entry.text, &" ".repeat(id.len()));
    id + &text
}

impl Data {
    fn open(&self) -> impl Iterator<Item = &Entry> {
        let entries = self.entries.iter();
        entries.filter(|entry| entry.done_at_ms.is_none())
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && self.words.is_none()
            && self.expired.is_none()
            && self.workspaces.is_empty()
            && self.checks.is_empty()
            && self.jobs.is_empty()
            && self.slots.is_empty()
            && self.notes.is_empty()
            && self.outdated_notes == 0
            && self.problems.is_empty()
    }

    fn named(&self, path: &str) -> String {
        let of = |slot: &&Slot| {
            let rest = path.strip_prefix(&*slot.dir)?;
            let is_below = rest.is_empty() || rest.starts_with(['/', '\\']);
            is_below.then(|| format!("@{}{}", slot.name, rest.replace('\\', "/")))
        };
        let slots = self.slots.iter();
        let slots = slots.filter(|slot| of(slot).is_some());
        let nearest = slots.max_by_key(|slot| slot.dir.len());
        nearest
            .and_then(|slot| of(&slot))
            .unwrap_or_else(|| path.to_owned())
    }

    fn written(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(written) = self.written_at_ms
            && self.open().next().is_some()
        {
            let mut line = format!("written {}", ago(written));
            if self.runs_since > 0 {
                line += &format!(", before the last {}", plural(self.runs_since, "run"));
            }
            if !self.changed_since.is_empty() {
                let files = self.changed_since.iter();
                let files: Vec<String> = files.map(|file| self.named(file)).collect();
                let files = first_of(&files, MAX_NEWER);
                line += &format!("; changed since: {files}");
            }
            lines.push(line);
        }
        lines.extend(self.in_doubt());
        for kind in Kind::ALL {
            let entries = self.open().filter(|entry| entry.doubt.is_none());
            let entries: Vec<&Entry> = entries.filter(|entry| entry.kind == kind).collect();
            if !entries.is_empty() {
                lines.push(kind.name().to_owned());
                lines.extend(entries.into_iter().map(entry_line));
            }
        }
        if let Some(words) = &self.words {
            lines.push(format!(
                "next, as you wrote with ash handover {}: {}",
                ago(words.written_at_ms),
                words.text
            ));
        }
        if let Some(Other {
            session,
            written_at_ms,
        }) = &self.other_session
        {
            lines.push(format!(
                "this session has no entries; those of another one about this place, written {}: \
                 aho --session {session}",
                ago(*written_at_ms)
            ));
        }
        lines
    }

    fn in_doubt(&self) -> Vec<String> {
        let entries = self.open().filter_map(|entry| {
            let doubt = entry.doubt.as_ref()?;
            let start = format!("  {} {} | {doubt} | ", entry.id, entry.kind.name());
            Some(start + &shown(&entry.text, "    "))
        });
        let notes = self.notes.iter().filter_map(|note| {
            let doubt = note.doubt.as_ref()?;
            let place = self.placed(note);
            Some(format!("  {} {place} | {doubt} | {}", note.id, note.text))
        });
        let mut lines: Vec<String> = entries.chain(notes).collect();
        if !lines.is_empty() {
            lines.insert(0, "in doubt".to_owned());
        }
        lines
    }

    fn placed(&self, note: &Note) -> String {
        let line = note.start.map_or(String::new(), |line| format!(":{line}"));
        let symbol = note.symbol.as_ref();
        let symbol = symbol.map_or(String::new(), |name| format!(" {name}"));
        format!("{}{line}{symbol}", self.named(&note.path))
    }

    fn found(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(Lost {
            after_ms,
            stopped,
            slots,
        }) = &self.expired
        {
            let time = output::duration(*after_ms);
            let mut line = format!("the session of ash was not used for {time} and has expired");
            if !stopped.is_empty() {
                line += &format!("; stopped: {}", stopped.join(", "));
            }
            if !slots.is_empty() {
                line += &format!("; names that are gone: {}", listed(slots));
            }
            lines.push(line);
        }
        lines.extend(self.problems.iter().cloned());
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
        let checks = self.checks.iter();
        lines.extend(checks.map(|check| format!("last check: {}", check.line)));
        let failed = self.failed_before.iter();
        lines.extend(failed.map(|check| format!("failed, not run again: {}", check.line)));
        if self.has_more_failed_before {
            lines.push("more checks failed before that and did not run again".to_owned());
        }
        lines.extend(self.jobs.iter().map(|job| format!("job: {}", job.line)));
        if !self.slots.is_empty() {
            lines.push(format!("names: {}", listed(&self.slots)));
        }
        let mut done: Vec<&Entry> = self.entries.iter().collect();
        done.retain(|entry| entry.done_at_ms.is_some());
        done.sort_by_key(|entry| std::cmp::Reverse((entry.done_at_ms, entry.id)));
        for entry in done.into_iter().take(MAX_DONE) {
            let text = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let text = ard::budget::elide_middle(&text, COMMAND);
            lines.push(format!("done: {} {text}", entry.id));
        }
        if self.outdated_notes > 0 {
            let count = plural(self.outdated_notes, "note");
            let command = crate::aho("notes");
            lines.push(format!("{count} about code that has changed: {command}"));
        }
        let sure = self.notes.iter().filter(|note| note.doubt.is_none());
        let noted =
            sure.map(|note| format!("note {} {}: {}", note.id, self.placed(note), note.text));
        lines.extend(noted);
        lines
    }

    pub fn text(&self, max: usize) -> String {
        let written = self.written();
        if self.is_empty() {
            let nothing = "[aho] nothing to hand over: no entry, change, run, job or note\n";
            let more = written.iter().map(|line| format!("{line}\n"));
            return nothing.to_owned() + &more.collect::<String>();
        }
        let mut text =
            "[aho] where the work stands, read just now; it wins over anything older\n".to_owned();
        for line in written {
            text += &line;
            text.push('\n');
        }
        let mut left = max.saturating_sub(text.chars().count());
        let lines = self.found();
        let total = lines.len();
        for (index, line) in lines.into_iter().enumerate() {
            let length = line.chars().count() + 1;
            if length > left {
                text += &format!(
                    "{} left out; all: {}\n",
                    plural(total - index, "line"),
                    crate::aho("--max-chars 30000")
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
