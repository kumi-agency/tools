use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use ard::config::{Config, OnInvalid, Overrides};
use ard::diff;
use ard::language::Language;
use ard::model::{Error, ErrorCode};
use ard::notes::{Code, Evidence, Run, Witness};
use ash::chosen::{self, Repeated};
use ash::errors;
use ash::output::Target;
use ash::record::Record;
use ash::rerun;
use ash::session::{Id, Session, workspace};
use ash::text::ash;

use crate::entries::{Entry, Kind};
use crate::handover::{MAX_NEWER, first_of};

const MAX_CHANGED: usize = 300;
const GONE: &str = "gone";
const UNKNOWN: &str = "changed after the run";

pub fn of_run(
    number: u64,
    needs_success: bool,
    session: &str,
    current: &Path,
) -> Result<Run, Error> {
    let refused = |message| Err(Error::new(ErrorCode::NotFound, message));
    let found = Session::open(Some(session), current);
    let found = found.and_then(|session| session.find(Some(&Id::Number(number))));
    let record = found.map_err(|error| Error::new(ErrorCode::NotFound, error.message))?;
    if record.is_open() {
        let wait = ash(&format!("wait {number}"));
        return refused(format!(
            "run {number} has not ended yet; to wait for it: {wait}"
        ));
    }
    if let Some(why) = failure(&record).filter(|_| needs_success) {
        let log = ash(&format!("log {number}"));
        return refused(format!("run {number} {why}; to see it: {log}"));
    }
    let dir = record.job.place.dir.as_path();
    let ended_at_ms = record.started_at + record.outcome.duration_ms;
    Ok(Run {
        number,
        dir: dir.display().to_string(),
        ended_at_ms,
        code: needs_success
            .then(|| code_of(dir, ended_at_ms, current))
            .flatten(),
    })
}

pub fn is_check(record: &Record) -> bool {
    match chosen::repeated(&record.job.script) {
        Repeated::Known(_) => true,
        Repeated::Unknown(_) => rerun::result(record).is_some(),
        _ => false,
    }
}

pub fn failure(record: &Record) -> Option<String> {
    let target = Target::new(&record.job, record.now());
    if !target.outcome.is_ok() {
        return Some(format!("has failed with {}", target.end()));
    }
    let result = rerun::result(record).filter(|_| is_check(record));
    let result = result.filter(|result| tells_of_failure(result))?;
    let found = errors::find(record.job.log.as_path(), record.job.place.dir.as_path());
    let is_sure = found.is_ok_and(|found| !found.failed_tests.is_empty());
    is_sure.then(|| {
        let result = target.secrets.hide(&result);
        format!(
            "has a test that failed, although it has {} ({result})",
            target.end()
        )
    })
}

pub fn tells_of_failure(result: &str) -> bool {
    let words = result.split(|c: char| !c.is_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let is_some = |word: &str| word.parse::<u64>().is_ok_and(|count| count > 0);
    let is_failure = |word: &str| {
        let word = word.to_ascii_lowercase();
        word.starts_with("fail") || word.starts_with("error")
    };
    words.contains(&"FAILED")
        || words
            .windows(2)
            .any(|pair| is_some(pair[0]) && is_failure(pair[1]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    New,
    Known,
}

type Files = BTreeMap<String, Change>;

fn code_of(dir: &Path, ended_at_ms: u64, current: &Path) -> Option<Code> {
    let top = workspace(dir)?;
    let commit = commit_of(top)?;
    let files = changed(&commit, dir, top, current)?;
    if files.len() > MAX_CHANGED {
        return None;
    }
    let print = |path: &String| {
        let path = top.join(path);
        match modified_at(&path).is_some_and(|time| time > ended_at_ms) {
            true => UNKNOWN.to_owned(),
            false => print_of(&path),
        }
    };
    let changed = files.keys().map(|path| (path.clone(), print(path)));
    Some(Code {
        changed: changed.collect(),
        commit,
    })
}

pub fn modified_at(path: &Path) -> Option<u64> {
    let time = path.metadata().and_then(|found| found.modified()).ok()?;
    let time = time.duration_since(UNIX_EPOCH).ok()?;
    Some(time.as_millis() as u64)
}

fn print_of(path: &Path) -> String {
    fs::read(path).map_or(GONE.to_owned(), |content| Code::print(&content))
}

fn commit_of(top: &Path) -> Option<String> {
    let (program, args) = match top.join(".git").exists() {
        true => ("git", &["rev-parse", "--verify", "--quiet", "HEAD"][..]),
        false => (
            "jj",
            &[
                "--no-pager",
                "--color=never",
                "--ignore-working-copy",
                "log",
                "--no-graph",
                "--revisions=@-",
                "--template",
                "commit_id ++ \"\\n\"",
            ][..],
        ),
    };
    let mut command = Command::new(program);
    command.args(args).current_dir(top).stdin(Stdio::null());
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(name);
    }
    let output = command.output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let mut lines = text.lines();
    let only = lines.next()?.to_owned();
    (output.status.success() && lines.next().is_none()).then_some(only)
}

fn changed(commit: &str, dir: &Path, top: &Path, current: &Path) -> Option<Files> {
    let is_git = top.join(".git").exists();
    let given = |revision: &str| (!is_git).then(|| revision.to_owned());
    let revisions = is_git.then(|| commit.into());
    let query = diff::Query {
        request: diff::Request {
            args: revisions.into_iter().chain([dir.into()]).collect(),
            from: given(commit),
            to: given("@"),
            ..diff::Request::default()
        },
        stat: true,
        is_json: true,
        ..diff::Query::default()
    };
    let limits = Overrides {
        max_chars: Some(NonZeroUsize::MAX),
        ..Overrides::default()
    };
    let limits = Config::resolve(&limits, OnInvalid::UseDefault, |_| None).ok()?;
    let data = diff::diff(&query, &limits).ok()?.data;
    let files = data.files.into_iter().map(|file| {
        let change = match file.untracked || file.status == "added" {
            true => Change::New,
            false => Change::Known,
        };
        (inside(current, top, &file.path), change)
    });
    Some(files.collect())
}

pub fn inside(current: &Path, top: &Path, shown: &str) -> String {
    let mut whole = PathBuf::new();
    for part in current.join(shown).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                whole.pop();
            }
            part => whole.push(part),
        }
    }
    match whole.strip_prefix(top) {
        Ok(path) => path.display().to_string(),
        Err(_) => shown.to_owned(),
    }
}

#[derive(Default)]
pub struct Judge {
    current: PathBuf,
    known: RefCell<HashMap<(String, String), Option<Files>>>,
}

impl Judge {
    pub fn new(current: &Path) -> Self {
        Self {
            current: current.to_owned(),
            ..Self::default()
        }
    }

    pub fn doubt_of(&self, entry: &Entry) -> Option<String> {
        let is_open = entry.done_at_ms.is_none() && entry.kind != Kind::Failed;
        let run = entry.evidence.run.as_ref().filter(|_| is_open)?;
        self.code_since(run)
    }

    fn code_since(&self, run: &Run) -> Option<String> {
        let code = run.code.as_ref()?;
        let dir = Path::new(&run.dir);
        let top = workspace(dir)?;
        let mut known = self.known.borrow_mut();
        let now = known
            .entry((code.commit.clone(), run.dir.clone()))
            .or_insert_with(|| changed(&code.commit, dir, top, &self.current));
        let now = now.as_ref()?;
        let is_other = |path: &str| match code.changed.get(path).map(String::as_str) {
            Some(UNKNOWN) | None => true,
            Some(print) => print_of(&top.join(path)) != print,
        };
        let is_code = |path: &str| Language::of(Path::new(path)).is_some_and(Language::is_code);
        let counts = |path: &str, change: Change| match change {
            Change::New => is_code(path),
            Change::Known => !is_prose(path),
        };
        let found = now.iter();
        let found = found.filter(|(path, change)| counts(path, **change) && is_other(path));
        let reverted = code.changed.iter().filter(|(path, print)| {
            *print != UNKNOWN && !now.contains_key(*path) && is_code(path) && is_other(path)
        });
        let files = found.map(|(path, _)| path);
        let files = files.chain(reverted.map(|(path, _)| path));
        let files: Vec<String> = files.cloned().collect();
        (!files.is_empty()).then(|| {
            let files = first_of(&files, MAX_NEWER);
            format!("code changed since run {}: {files}", run.number)
        })
    }
}

fn is_prose(path: &str) -> bool {
    let ending = Path::new(path)
        .extension()
        .and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| ["md", "markdown", "rst", "adoc"].contains(&ending))
}

impl Witness for Judge {
    fn edit_missing_in(&self, file: &Path) -> Option<String> {
        aed::pending::latest(file)
    }

    fn doubt(&self, evidence: &Evidence, file: &Path) -> Option<String> {
        let edit = evidence.edit.as_ref();
        let edit = edit.filter(|id| aed::pending::is_pending(id, file));
        let edit = edit.map(|id| {
            let name = file.file_name().unwrap_or_default().display();
            format!("an edit of {name} was not written (aed retry {id})")
        });
        let run = evidence.run.as_ref().and_then(|run| self.code_since(run));
        let doubts: Vec<String> = edit.into_iter().chain(run).collect();
        (!doubts.is_empty()).then(|| doubts.join("; "))
    }
}
