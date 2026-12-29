use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use ignore::WalkBuilder;
use regex::{Regex, bytes};
use serde::Serialize;

use crate::change::Change;
use crate::document::{Charset, Document, MAX_BYTES};
use crate::guard::{Guard, Target, holds_secrets};
use crate::plan::{Plan, plural};
use crate::problem::{Code, Problem};
use crate::report::{Body, window};
use crate::run::Request;
use crate::script::{Count, Edit, Op, Search as Pattern, Target as Goal, Written};

const MAX_FILES: usize = 100;
const MAX_NOTED: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub word: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub path: String,
    pub count: Option<usize>,
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Found {
    pub old: String,
    pub new: String,
    pub searched: usize,
    pub parts: Vec<Place>,
    pub already: Vec<Place>,
    pub names: Vec<String>,
    pub skipped: Vec<Skipped>,
}

pub struct Search<'a> {
    whole: Regex,
    parts: Option<Regex>,
    already: Regex,
    raw: bytes::Regex,
    guard: &'a Guard,
    encoding: Option<Charset>,
    is_ascii: bool,
    reals: HashSet<PathBuf>,
    files: Vec<PathBuf>,
    problems: Vec<Problem>,
    parts_of: BTreeMap<String, Place>,
    found: Found,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn whole_word(text: &str) -> String {
    let edge = |c: Option<char>, mark| if c.is_some_and(is_word) { mark } else { "" };
    let start = edge(text.chars().next(), r"\b{start-half}");
    let end = edge(text.chars().next_back(), r"\b{end-half}");
    format!("{start}{}{end}", regex::escape(text))
}

fn literal(text: &str) -> String {
    let mut out = String::new();
    for (at, c) in text.char_indices() {
        let rest = text[at..].trim_start_matches('$');
        let is_last = text[at + c.len_utf8()..].len() == rest.len();
        if c == '$' && is_last && rest.starts_with(|c: char| c.is_ascii_digit() || c == '{') {
            out.push('$');
        }
        out.push(c);
    }
    out
}

pub fn edit(old: &str, new: &str) -> Edit {
    let pattern = Pattern {
        count: Count::All,
        scope: None,
        text: vec![whole_word(old)],
        is_whole: false,
        is_last: false,
    };
    Edit {
        index: 1,
        line: 0,
        target: Goal::Every,
        op: Op::Regex(pattern, vec![literal(new)]),
        written: Written::default(),
    }
}

pub fn joined(given: &Path, rest: &Path) -> PathBuf {
    let given = given.to_string_lossy();
    let mut shown = match given.as_ref() {
        "." | "./" => String::new(),
        given => given.trim_end_matches(std::path::is_separator).to_owned(),
    };
    for part in rest.components() {
        if let Component::Normal(part) = part {
            if !shown.is_empty() || given.starts_with('/') {
                shown.push('/');
            }
            shown += &part.to_string_lossy();
        }
    }
    shown.into()
}

impl<'a> Search<'a> {
    pub fn new(
        old: &str,
        new: &str,
        guard: &'a Guard,
        encoding: Option<Charset>,
    ) -> Result<Self, Problem> {
        for (text, what) in [(old, "old"), (new, "new")] {
            if text.is_empty() || text.contains(['\n', '\r']) {
                return Err(Problem::usage(format!(
                    "the {what} name has to be one line of text"
                )));
            }
        }
        if old == new {
            return Err(Problem::usage("the new name is the same as the old"));
        }
        let regex = |pattern: &str| Regex::new(pattern).map_err(|e| Problem::usage(e.to_string()));
        let literal = regex::escape(old);
        let raw = bytes::Regex::new(&literal).map_err(|e| Problem::usage(e.to_string()))?;
        let parts = old
            .chars()
            .all(is_word)
            .then(|| regex(&format!(r"\w*{literal}\w*")));
        Ok(Self {
            whole: regex(&whole_word(old))?,
            parts: parts.transpose()?,
            already: regex(&whole_word(new))?,
            raw,
            guard,
            encoding,
            is_ascii: old.is_ascii(),
            reals: HashSet::new(),
            files: Vec::new(),
            problems: Vec::new(),
            parts_of: BTreeMap::new(),
            found: Found {
                old: old.to_owned(),
                new: new.to_owned(),
                ..Found::default()
            },
        })
    }

    pub fn run(mut self, given: &[PathBuf]) -> Result<(Vec<PathBuf>, Found), Vec<Problem>> {
        if given.is_empty() {
            return Err(vec![Problem::usage(
                "name files or directories as well, as in: aed rename OLD NEW src tests",
            )]);
        }
        for path in given {
            match self.guard.check_directory(path) {
                Ok(Some(directory)) => self.walk(path, &directory),
                Ok(None) => self.one(path),
                Err(problem) => self.problems.push(problem),
            }
        }
        if !self.problems.is_empty() {
            return Err(self.problems);
        }
        self.found.parts = self.parts_of.into_values().collect();
        self.found
            .parts
            .sort_by_key(|part| (part.path.clone(), part.line));
        if !self.files.is_empty() {
            return Ok((self.files, self.found));
        }
        let mut message = format!(
            "'{}' is no whole word in {}",
            self.found.old,
            plural(self.found.searched, "file")
        );
        for note in self.found.notes() {
            message += "\n";
            message += &note;
        }
        Err(vec![Problem::not_found(message)])
    }

    fn walk(&mut self, given: &Path, directory: &Path) {
        let mut builder = WalkBuilder::new(directory);
        builder
            .hidden(false)
            .parents(true)
            .require_git(false)
            .sort_by_file_name(|a, b| a.cmp(b))
            .filter_entry(|entry| {
                let name = entry.file_name();
                !(name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".jj"))
            });
        for entry in builder.build() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.found.skipped.push(Skipped {
                        path: given.display().to_string(),
                        count: None,
                        why: error.to_string(),
                    });
                    continue;
                }
            };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let rest = entry.path().strip_prefix(directory).unwrap_or(entry.path());
            let shown = joined(given, rest);
            match self.guard.check(&shown) {
                Ok(target) => self.look(&target, false),
                Err(problem) => {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    let may_read = problem.code == Code::Protected && !holds_secrets(&name);
                    let count = may_read.then(|| self.raw_count(entry.path())).flatten();
                    if count != Some(0) {
                        self.skip(&shown.to_string_lossy(), count, problem.message);
                    }
                }
            }
        }
    }

    fn one(&mut self, path: &Path) {
        match self.guard.check(path) {
            Ok(target) if target.real.is_file() => self.look(&target, true),
            Ok(target) => {
                let problem = Problem::new(Code::Io, "no such file or directory");
                self.problems.push(problem.in_file(&target.shown));
            }
            Err(problem) => self.problems.push(problem),
        }
    }

    fn raw_count(&self, path: &Path) -> Option<usize> {
        let mut bytes = Vec::new();
        let file = File::open(path).ok()?;
        file.take(MAX_BYTES).read_to_end(&mut bytes).ok()?;
        Some(self.raw.find_iter(&bytes).count())
    }

    fn skip(&mut self, path: &str, count: Option<usize>, why: String) {
        self.found.skipped.push(Skipped {
            path: path.to_owned(),
            count,
            why,
        });
    }

    fn look(&mut self, target: &Target, is_named: bool) {
        if !self.reals.insert(target.real.clone()) {
            return;
        }
        self.found.searched += 1;
        if let Some(name) = target.real.file_name()
            && self.raw.is_match(name.to_string_lossy().as_bytes())
        {
            self.found.names.push(target.shown.clone());
        }
        let refused = match self.read(target) {
            Ok(None) => return,
            Ok(Some(document)) => {
                let text = document.text();
                self.note_words(target, &document);
                let count = self.whole.find_iter(text).count();
                if count == 0 {
                    return;
                }
                match self.guard.check_generated(target, text) {
                    Ok(()) => {
                        self.files.push(PathBuf::from(&target.shown));
                        return;
                    }
                    Err(problem) => (Some(count), problem),
                }
            }
            Err(problem) => (self.raw_count(&target.real), problem),
        };
        let (count, problem) = refused;
        if is_named {
            self.problems.push(problem.in_file(&target.shown));
        } else {
            self.skip(&target.shown, count, problem.message);
        }
    }

    fn read(&self, target: &Target) -> Result<Option<Document>, Problem> {
        let failed = |error: std::io::Error| Problem::new(Code::Io, error.to_string());
        let file = File::open(&target.real).map_err(failed)?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Problem::new(Code::Io, "is over 100 MB"));
        }
        let is_wide = bytes.starts_with(b"\xFF\xFE") || bytes.starts_with(b"\xFE\xFF");
        let may_hold = |regex: &bytes::Regex| regex.is_match(&bytes);
        let is_other = self.encoding.is_some_and(|one| one != Charset::Utf8);
        let is_plain = !is_wide && (self.is_ascii || !is_other);
        if is_plain && !may_hold(&self.raw) {
            return Ok(None);
        }
        Document::new(bytes, self.encoding).map(Some)
    }

    fn note_words(&mut self, target: &Target, document: &Document) {
        let text = document.text();
        let old = &self.found.old;
        for part in self.parts.iter().flat_map(|parts| parts.find_iter(text)) {
            if part.as_str() == old {
                continue;
            }
            let place = self.parts_of.entry(part.as_str().to_owned());
            let place = place.or_insert_with(|| Place {
                path: target.shown.clone(),
                line: document.line_of(part.start()),
                word: part.as_str().to_owned(),
                count: 0,
            });
            place.count += 1;
        }
        let mut already = self.already.find_iter(text);
        if let Some(first) = already.next() {
            self.found.already.push(Place {
                path: target.shown.clone(),
                line: document.line_of(first.start()),
                word: self.found.new.clone(),
                count: 1 + already.count(),
            });
        }
    }
}

fn listed(items: impl ExactSizeIterator<Item = String>) -> String {
    let more = items.len().saturating_sub(MAX_NOTED);
    let shown: Vec<String> = items.take(MAX_NOTED).collect();
    let more = match more {
        0 => String::new(),
        more => format!(", and {more} more"),
    };
    shown.join(", ") + &more
}

impl Found {
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.already.is_empty() {
            let places = self.already.iter();
            let places = listed(places.map(|one| format!("{}:{}", one.path, one.line)));
            notes.push(format!(
                "'{}' was there before, so two things may now share the name: {places}",
                self.new
            ));
        }
        if !self.parts.is_empty() {
            let parts = self.parts.iter();
            let parts =
                listed(parts.map(|one| format!("{} ({}:{})", one.word, one.path, one.line)));
            notes.push(format!("longer words with it stay: {parts}"));
        }
        if !self.names.is_empty() {
            let names = listed(self.names.iter().cloned());
            notes.push(format!("names of files stay: {names}"));
        }
        let shown = self.skipped.iter().take(MAX_NOTED).map(|one| {
            let count = one.count.map_or(String::new(), |count| {
                format!(" has it {}, but", plural(count, "time"))
            });
            format!("{}{count} {}", one.path, one.why)
        });
        notes.extend(shown);
        if let Some(more @ 1..) = self.skipped.len().checked_sub(MAX_NOTED) {
            notes.push(format!("{} not changed", plural(more, "more file")));
        }
        notes
    }
}

pub fn body(
    found: &Found,
    changes: &[Change],
    plan: &Plan,
    notes: &[String],
    request: &Request,
) -> Body {
    let hits = plan.done.iter().flat_map(|done| &done.hits);
    let mut counts = vec![0; changes.len()];
    for hit in hits {
        counts[hit.source] += 1;
    }
    let what = match request.is_preview {
        true => "would rename",
        false => "renamed",
    };
    let mut text = format!(
        "{what} {} to {}: {} in {}\n",
        found.old,
        found.new,
        plural(counts.iter().sum(), "place"),
        plural(changes.len(), "file")
    );
    let mut left = request.max_chars;
    let mut is_cut = false;
    for (index, (change, count)) in changes.iter().zip(&counts).enumerate() {
        if index == MAX_FILES {
            let _ = writeln!(text, "... {}", plural(changes.len() - index, "more file"));
            is_cut = true;
            break;
        }
        let _ = writeln!(text, "{}: {count}{}", change.shown, notes[index]);
        if !request.is_preview || left == 0 {
            is_cut |= request.is_preview;
            continue;
        }
        let new: Vec<&str> = change.new_text.split('\n').collect();
        for line in change.runs.iter().flat_map(|run| run.new.clone()) {
            let (shown, is_short) = window(new[line], None);
            is_cut |= is_short;
            let shown = format!("{:>5} {shown}\n", line + 1);
            let length = shown.chars().count();
            if length > left {
                text += "      ...\n";
                left = 0;
                is_cut = true;
                break;
            }
            left -= length;
            text += &shown;
        }
    }
    for note in found.notes() {
        let _ = writeln!(text, "check: {note}");
    }
    Body { text, is_cut }
}
