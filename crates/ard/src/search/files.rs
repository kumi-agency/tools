use std::ffi::OsString;
use std::fmt::Write;
use std::num::NonZeroUsize;
use std::path::Path;

use serde::Serialize;

use super::page::label;
use super::tally::{Found, Tally};
use super::{Query, after_saving, scan};
use crate::config::{Config, Overrides};
use crate::encoding::TextEncoding;
use crate::files::with_slashes;
use crate::model::{Envelope, Error, ErrorCode};
use crate::reader::{line_range, plural, truncation_note};
use crate::resume::{command_line, json_args};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    Names,
    Counts,
    Lacking,
}

#[derive(Debug, Serialize)]
pub struct FilesData {
    pub pattern: String,
    pub path: String,
    pub paths: Vec<String>,
    pub first_file: usize,
    pub more: bool,
    pub remaining_files: usize,
    pub total_matches: usize,
    pub total_files: usize,
    pub unreadable: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdin: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    pub files: Vec<FileCount>,
}

#[derive(Debug, Serialize)]
pub struct FileCount {
    pub path: String,
    pub matches: usize,
}

#[derive(Debug)]
pub struct FilesResult {
    pub data: FilesData,
    lines: Vec<String>,
    query: Query,
    unreadable_note: Option<String>,
}

pub(super) struct Files {
    query: Query,
    limit: Option<NonZeroUsize>,
    chars_left: usize,
    tally: Tally,
    files: Vec<FileCount>,
    lines: Vec<String>,
    is_full: bool,
}

impl Files {
    pub fn new(query: &Query, limit: Option<NonZeroUsize>, config: &Config) -> Self {
        Self {
            query: query.clone(),
            limit,
            chars_left: config.max_chars.get(),
            tally: Tally::default(),
            files: Vec::new(),
            lines: Vec::new(),
            is_full: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn finish(self) -> FilesResult {
        let paths = self.query.path_names();
        let is_lacking = self.query.listing == Some(Listing::Lacking);
        let remaining_files = self.tally.files - self.query.skip - self.files.len();
        FilesResult {
            data: FilesData {
                pattern: self.query.pattern.clone(),
                path: paths.join(" "),
                paths,
                first_file: self.query.skip + 1,
                more: remaining_files > 0,
                remaining_files,
                total_matches: if is_lacking { 0 } else { self.tally.matches },
                total_files: self.tally.files,
                unreadable: self.tally.unreadable,
                stdin: self.query.stdin_state(),
                interrupted: self.query.is_interrupted(),
                files: self.files,
            },
            lines: self.lines,
            unreadable_note: self.tally.unreadable_note(),
            query: self.query,
        }
    }
}

impl Found for Files {
    fn tally(&mut self) -> &mut Tally {
        &mut self.tally
    }

    fn wanted(&self) -> usize {
        0
    }

    fn is_full(&self) -> bool {
        self.is_full
    }

    fn take(&mut self, path: &Path, _: &TextEncoding, _: Vec<scan::Line>, matches: usize) {
        self.tally.add(matches);
        if self.is_full || matches == 0 || self.tally.files <= self.query.skip {
            return;
        }
        let path = with_slashes(path);
        let mut line = label(&path);
        if self.query.listing == Some(Listing::Counts) {
            let _ = write!(line, ":{matches}");
        }
        let cost = line.chars().count() + 1;
        let is_over = self
            .limit
            .is_some_and(|limit| self.files.len() == limit.get());
        if is_over || (cost > self.chars_left && !self.is_empty()) {
            self.is_full = true;
            return;
        }
        self.chars_left = self.chars_left.saturating_sub(cost);
        self.lines.push(line);
        let is_lacking = self.query.listing == Some(Listing::Lacking);
        self.files.push(FileCount {
            path: path.to_string_lossy().into_owned(),
            matches: if is_lacking { 0 } else { matches },
        });
    }
}

impl FilesResult {
    pub fn unreadable(&self) -> Option<Error> {
        let note = self.unreadable_note.clone()?;
        Some(Error::new(ErrorCode::Io, note))
    }

    fn next_search(&self, limits: &Overrides) -> Vec<OsString> {
        let next = Query {
            skip: self.query.skip + self.data.files.len(),
            ..self.query.with_saved_stdin()
        };
        next.args(limits)
    }

    pub fn to_text(&self, limits: &Overrides) -> String {
        let mut out = self.header();
        out.push('\n');
        for line in &self.lines {
            let _ = writeln!(out, "{line}");
        }
        if self.data.more
            && let Some(command) = command_line(&self.next_search(limits))
        {
            let _ = if self.query.reads_stdin() {
                writeln!(out, "{}", after_saving(&command))
            } else {
                writeln!(out, "next: {command}")
            };
        }
        if let Some(hint) = self.query.unread_hint() {
            let _ = writeln!(out, "{hint}");
        }
        out
    }

    pub fn to_envelope(self, limits: &Overrides) -> Envelope<FilesData> {
        let next = self.data.more.then(|| self.next_search(limits));
        let error = self.unreadable();
        let envelope = Envelope::success("search", self.data).incomplete(error);
        match next {
            Some(_) if self.query.reads_stdin() => envelope.truncated(None),
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
    }

    fn header(&self) -> String {
        let data = &self.data;
        let at_least = if data.unreadable > 0 { "at least " } else { "" };
        let ending = if data.total_matches == 1 { "" } else { "es" };
        let matches = format!("{at_least}{} match{ending}", data.total_matches);
        let shown = data.files.len();
        let is_lacking = self.query.listing == Some(Listing::Lacking);
        let note = self.query.stdin_note();
        if shown == data.total_files {
            let files = if self.query.reads_only_stdin() {
                "stdin".to_owned()
            } else {
                plural(shown, "file")
            };
            return if is_lacking {
                format!("{at_least}{files} without a match{note}")
            } else {
                format!("{matches} in {files}{note}")
            };
        }
        let what = if is_lacking {
            "without a match".to_owned()
        } else {
            format!("with {matches}")
        };
        format!(
            "file{} {} of {at_least}{} {what}{}{note}",
            if shown == 1 { "" } else { "s" },
            line_range(data.first_file, data.first_file + shown - 1),
            data.total_files,
            truncation_note(data.more),
        )
    }
}
