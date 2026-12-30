use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::layout::{Layout, Record, cell, position_name};
use crate::budget::{Budget, elide_middle};
use crate::config::{Config, Overrides};
use crate::content::Content;
use crate::errors::Lines;
use crate::language::Language;
use crate::model::{Envelope, Error, ErrorCode};
use crate::reader::{
    Line, ReadData, Reading, View, encoding_cell, header_path, line_prefix, on_one_line, plural,
    truncation_note,
};
use crate::resume::{Resume, command_line, json_args, operand, outline_args, push_limits};
use crate::similar::closest_names;
use crate::symbol::{Extract, Pick};
use crate::syntax::{self, Text};

const MAX_SUGGESTIONS: usize = 5;
const MIN_CELL: usize = 20;
const MAX_SHOWN_NAMES: usize = 200;

#[derive(Debug)]
pub struct Request<'a> {
    pub path: &'a Path,
    pub names: &'a [String],
    pub line: Option<usize>,
    pub skip: usize,
}

#[derive(Debug, Default)]
struct Wanted {
    columns: Vec<usize>,
    values: Vec<(usize, Vec<String>)>,
    rows: Vec<usize>,
}

#[derive(Debug)]
pub enum Answer {
    Rows(Box<Rows>),
    Row(Box<Extract>),
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub line: usize,
    pub end: usize,
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct Rows {
    pub path: String,
    pub language: &'static str,
    pub encoding: String,
    pub encoding_guessed: bool,
    pub replacements: usize,
    pub columns: Vec<String>,
    pub total_rows: usize,
    pub skipped_rows: usize,
    pub remaining_rows: usize,
    pub rows: Vec<Row>,
    #[serde(skip)]
    condition: String,
    #[serde(skip)]
    command: Vec<OsString>,
    #[serde(skip)]
    file: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct Missing {
    pub path: String,
    pub suggestions: Vec<String>,
    #[serde(skip)]
    file: PathBuf,
}

#[derive(Debug)]
pub struct NotFound {
    pub error: Error,
    pub missing: Option<Missing>,
}

impl From<Error> for NotFound {
    fn from(error: Error) -> Self {
        Self {
            error,
            missing: None,
        }
    }
}

fn find_name(names: &[String], wanted: &str) -> Option<usize> {
    let wanted = wanted.trim();
    let exact = names.iter().position(|name| name == wanted);
    let lower = wanted.to_lowercase();
    let ignoring_case = || names.iter().position(|name| name.to_lowercase() == lower);
    let by_position = || (0..names.len()).find(|index| position_name(*index) == wanted);
    exact.or_else(ignoring_case).or_else(by_position)
}

impl Wanted {
    fn new(request: &Request, layout: &Layout) -> Result<Self, NotFound> {
        let mut wanted = Self::default();
        for name in request.names {
            if let Some(column) = find_name(&layout.names, name) {
                wanted.columns.push(column);
                continue;
            }
            let inside = name.trim().strip_prefix('[');
            let inside = inside.and_then(|name| name.strip_suffix(']'));
            if let Some(row) = inside.and_then(|row| row.parse().ok()) {
                wanted.rows.push(row);
                continue;
            }
            let mut marks = name.match_indices('=');
            let condition = marks.find_map(|(at, _)| {
                let column = find_name(&layout.names, &name[..at])?;
                Some((column, name[at + 1..].trim_start_matches('=')))
            });
            let Some((column, value)) = condition else {
                return Err(no_column(request.path, name, layout));
            };
            let known = wanted.values.iter_mut().find(|(other, _)| *other == column);
            match known {
                Some((_, values)) => values.push(value.to_owned()),
                None => wanted.values.push((column, vec![value.to_owned()])),
            }
        }
        Ok(wanted)
    }

    fn takes(&self, index: usize, record: &Record, line: Option<usize>, text: &str) -> bool {
        let is_row = self.rows.is_empty() || self.rows.contains(&index);
        let holds_line = line.is_none_or(|line| (record.line..=record.last).contains(&line));
        let has_value = |(column, values): &(usize, Vec<String>)| {
            let value = record.cells.get(*column).map(|range| cell(text, range));
            let value = value.unwrap_or_default();
            values.iter().any(|wanted| wanted.trim() == value.trim())
        };
        is_row && holds_line && self.values.iter().all(has_value)
    }

    fn is_all(&self) -> bool {
        self.rows.is_empty() && self.values.is_empty()
    }

    fn condition(&self, layout: &Layout, line: Option<usize>) -> String {
        let rows = self.rows.iter().map(|row| format!("[{row}]"));
        let rows: Vec<String> = rows.collect();
        let rows = (!rows.is_empty()).then(|| rows.join(" or "));
        let values = self.values.iter().map(|(column, values)| {
            let values: Vec<String> = values.iter().map(|value| on_one_line(value)).collect();
            format!("{}={}", layout.names[*column], values.join(" or "))
        });
        let line = line.map(|line| format!("line {line}"));
        let all: Vec<String> = rows.into_iter().chain(values).chain(line).collect();
        all.join(", ")
    }
}

fn no_column(path: &Path, name: &str, layout: &Layout) -> NotFound {
    let shown = path.display();
    let wanted = name.split('=').next().unwrap_or(name);
    let names = layout.names.iter().map(String::as_str);
    let similar = closest_names(wanted, names, MAX_SUGGESTIONS).into_iter();
    NotFound {
        error: Error::new(
            ErrorCode::NotFound,
            format!("no column '{wanted}' in '{shown}'"),
        ),
        missing: Some(Missing {
            path: path.to_string_lossy().into_owned(),
            suggestions: similar.map(str::to_owned).collect(),
            file: path.to_path_buf(),
        }),
    }
}

impl Missing {
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if !self.suggestions.is_empty() {
            let _ = writeln!(out, "similar: {}", self.suggestions.join(", "));
        }
        if let Some(command) = command_line(&outline_args(&self.file)) {
            let _ = writeln!(out, "all columns: {command}");
        }
        out
    }
}

pub fn select(request: &Request, config: &Config) -> Result<Answer, NotFound> {
    let mut content = Content::open(request.path)?;
    let Text {
        text,
        language,
        encoding,
        replacements,
    } = syntax::read_text(request.path, &mut content)?;
    let layout = Layout::new(&text, language);
    let wanted = Wanted::new(request, &layout)?;
    let is_whole = wanted.columns.is_empty();
    let columns: Vec<usize> = match is_whole {
        true => (0..layout.names.len()).collect(),
        false => wanted.columns.clone(),
    };
    let mut budget = Budget::new(config);
    let mut rows: Vec<Row> = Vec::new();
    let mut total = 0;
    let mut only = None;
    for (index, record) in layout.rows(&text).enumerate() {
        if !wanted.takes(index, &record, request.line, &text) {
            continue;
        }
        total += 1;
        if total == 1 {
            only = Some(Lines {
                start: record.line,
                end: record.last,
            });
        }
        if total <= request.skip || budget.is_exhausted() {
            continue;
        }
        let cells = columns
            .iter()
            .map(|column| match record.cells.get(*column) {
                Some(range) => cell(&text, range),
                None => Cow::Borrowed(""),
            });
        let cells: Vec<Cow<str>> = cells.collect();
        rows.extend(admit(&record, &cells, &mut budget, config));
    }
    let condition = wanted.condition(&layout, request.line);
    let shown = request.path.display();
    if total == 0 && !(wanted.is_all() && request.line.is_none()) {
        let message = format!("no row of '{shown}' has {condition}");
        return Err(Error::new(ErrorCode::NotFound, message).into());
    }
    if request.skip > 0 && request.skip >= total {
        let message = format!(
            "cannot skip {}: '{shown}' has {} to show",
            request.skip,
            plural(total, "row")
        );
        return Err(Error::new(ErrorCode::Usage, message).into());
    }
    if let Some(lines) = only.filter(|_| is_whole && total == 1) {
        let pick = Pick::of_row(request.path, language, lines);
        let (extract, _) = pick.read(Budget::new(config), config)?;
        return Ok(Answer::Row(Box::new(extract)));
    }
    let mut command: Vec<OsString> = vec!["ard".into(), "symbol".into(), operand(request.path)];
    command.extend(request.names.iter().map(OsString::from));
    if let Some(line) = request.line {
        command.extend(["--line".into(), line.to_string().into()]);
    }
    Ok(Answer::Rows(Box::new(Rows {
        path: request.path.to_string_lossy().into_owned(),
        language: language.name(),
        encoding: encoding.name(),
        encoding_guessed: encoding.is_guessed(),
        replacements,
        columns: columns
            .iter()
            .map(|column| layout.names[*column].clone())
            .collect(),
        total_rows: total,
        skipped_rows: request.skip,
        remaining_rows: total - request.skip - rows.len(),
        rows,
        condition,
        command,
        file: request.path.to_path_buf(),
    })))
}

fn admit(record: &Record, cells: &[Cow<str>], budget: &mut Budget, config: &Config) -> Option<Row> {
    let limit = config.max_line_len.get();
    let chars = |value: &str| value.chars().count();
    let mut values: Vec<String> = cells.iter().map(|value| on_one_line(value)).collect();
    let length = |values: &[String]| {
        values
            .iter()
            .map(|value| chars(value) + 1)
            .sum::<usize>()
            .saturating_sub(1)
    };
    let mut truncated = false;
    if length(&values) > limit {
        let mut each = limit;
        while length(&values) > limit && each > MIN_CELL {
            each = (each * 3 / 4).max(MIN_CELL);
            for value in &mut values {
                if chars(value) > each {
                    *value = elide_middle(value, each).into_owned();
                    truncated = true;
                }
            }
        }
    }
    let prefix = match config.no_line_numbers {
        true => 0,
        false => line_prefix(record.line, "").len(),
    };
    budget.admit_block(prefix, length(&values))?;
    Some(Row {
        line: record.line,
        end: record.last,
        values,
        truncated,
    })
}

impl Rows {
    fn next(&self, limits: &Overrides) -> Option<Vec<OsString>> {
        if self.remaining_rows == 0 {
            return None;
        }
        let mut args = self.command.clone();
        push_limits(&mut args, limits);
        if limits.no_line_numbers {
            args.push("-N".into());
        }
        let skip = self.skipped_rows + self.rows.len();
        args.extend(["--skip".into(), skip.to_string().into()]);
        Some(args)
    }

    pub fn to_text(&self, limits: &Overrides) -> String {
        let next = self.next(limits);
        let count = self.rows.len();
        let range = if count == self.total_rows {
            plural(count, "row")
        } else {
            let first = self.skipped_rows + 1;
            format!("rows {first}-{} of {}", first + count - 1, self.total_rows)
        };
        let with = match self.condition.as_str() {
            "" => String::new(),
            condition => format!(" with {condition}"),
        };
        let columns = self.columns.iter().map(|column| on_one_line(column));
        let columns = columns.collect::<Vec<_>>().join(", ");
        let mut out = format!(
            "{} | {range}{with} | {}{}{}\n",
            header_path(&self.path),
            elide_middle(
                &columns,
                MAX_SHOWN_NAMES.max(columns.chars().count().min(1000))
            ),
            encoding_cell(&self.encoding, self.encoding_guessed, self.replacements),
            truncation_note(next.is_some()),
        );
        for row in &self.rows {
            if !limits.no_line_numbers {
                out += &line_prefix(row.line, "");
            }
            out += &row.values.join("\t");
            out.push('\n');
        }
        let cut = self.rows.iter().filter(|row| row.truncated);
        let is_ending = next.is_some() || cut.clone().next().is_some();
        if limits.no_line_numbers && is_ending {
            out += "--\n";
        }
        if let Some(command) = next.and_then(|next| command_line(&next)) {
            let _ = writeln!(out, "next: {command}");
        }
        if let Some(first) = cut.clone().next() {
            let mut place = operand(&self.file);
            place.push(format!(":{}", first.line));
            if let Some(command) = command_line(&["ard".into(), "symbol".into(), place]) {
                let count = plural(cut.count(), "row");
                let _ = writeln!(out, "values cut in {count}; the first one whole: {command}");
            }
        }
        out
    }

    pub fn to_envelope(self, limits: &Overrides) -> Envelope<Self> {
        let next = self.next(limits);
        let envelope = Envelope::success("symbol", self);
        match next {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
    }
}

pub(crate) fn row_at(text: &str, language: Language, line: usize) -> Option<Lines> {
    let layout = Layout::new(text, language);
    let mut rows = layout.rows(text).take_while(|record| record.line <= line);
    let row = rows.find(|record| record.last >= line)?;
    Some(Lines {
        start: row.line,
        end: row.last,
    })
}

pub(crate) fn rows_of(text: &str, language: Language, lines: &[usize]) -> Vec<Lines> {
    let layout = Layout::new(text, language);
    let mut wanted = lines.iter().copied().peekable();
    let mut found = Vec::new();
    for record in layout.rows(text) {
        while wanted.next_if(|line| *line < record.line).is_some() {}
        if wanted.peek().is_none() {
            break;
        }
        if wanted.next_if(|line| *line <= record.last).is_some() {
            found.push(Lines {
                start: record.line,
                end: record.last,
            });
        }
    }
    found
}

pub(crate) fn read_row(
    path: &Path,
    content: &mut Content,
    lines: Lines,
    mut budget: Budget,
    config: &Config,
) -> Result<(Reading, Budget), Error> {
    let source = syntax::read_text(path, content)?;
    let text = &source.text;
    let layout = Layout::new(text, source.language);
    let record = layout.rows(text).find(|record| record.line == lines.start);
    let cells: Vec<Range<usize>> = record.map(|record| record.cells).unwrap_or_default();
    let mut empty = Vec::new();
    let mut shown: Vec<String> = Vec::new();
    for index in 0..cells.len().max(layout.names.len()) {
        let name = layout.names.get(index).cloned();
        let name = name.unwrap_or_else(|| position_name(index));
        match cells.get(index).map(|range| cell(text, range)) {
            Some(value) if !value.is_empty() => {
                shown.push(format!("{name}: {}", on_one_line(&value)));
            }
            _ => empty.push(name),
        }
    }
    if !empty.is_empty() {
        shown.push(format!("empty: {}", empty.join(", ")));
    }
    let whole: usize = shown.iter().map(|line| line.chars().count() + 1).sum();
    let widest = shown.iter().map(|line| line.chars().count()).max();
    let mut admitted: Vec<Line> = Vec::new();
    for line in &shown {
        let Some(clipped) = budget.admit(0, line) else {
            break;
        };
        admitted.push(Line {
            n: lines.start,
            text: clipped.text.to_owned(),
            truncated_chars: clipped.truncated_chars,
            heading: false,
        });
    }
    let is_cut = admitted.iter().any(|line| line.truncated_chars > 0);
    let hidden = (is_cut || admitted.len() < shown.len()).then(|| Resume::Row {
        line: lines.start,
        width: widest.unwrap_or(1).max(config.max_line_len.get()),
        chars: whole.max(config.max_chars.get()),
    });
    let total = text.bytes().filter(|byte| *byte == b'\n').count();
    let total_lines = total + usize::from(!text.is_empty() && !text.ends_with('\n'));
    let reading = Reading {
        data: ReadData {
            path: path.to_string_lossy().into_owned(),
            format: Some("row"),
            encoding: source.encoding.name(),
            encoding_guessed: source.encoding.is_guessed(),
            replacements: source.replacements,
            start: lines.start,
            end: lines.end,
            col: 1,
            total_lines,
            remaining_lines: total_lines.saturating_sub(lines.end),
            lines: admitted,
        },
        hidden: hidden.into_iter().collect(),
        rest: Vec::new(),
        past_end: None,
        has_outline: false,
        view: Some(View::Row),
        is_raw: false,
        note: None,
    };
    Ok((reading, budget))
}
