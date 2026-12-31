use std::ffi::OsString;
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

use serde::Serialize;

use crate::budget::{Budget, elide_middle};
use crate::config::{Config, Overrides};
use crate::errors::{Lines, list_lines};
use crate::model::{Envelope, Error, ErrorCode};
use crate::reader::{encoding_cell, header_path, line_range, plural, truncation_note};
use crate::resume::{Resume, command_line, json_args, operand, part_args};
use crate::syntax::{self, Kind, Structure, Symbol};
use crate::table::Facts;

const MAX_INDENT: usize = 20;
const MAX_NAME: usize = 200;
const MAX_CUT_SHOWN: usize = 8;

#[derive(Debug, Serialize)]
pub struct OutlineData {
    pub path: String,
    pub language: &'static str,
    pub encoding: String,
    pub encoding_guessed: bool,
    pub replacements: usize,
    pub partial: bool,
    pub unparsed: Vec<Lines>,
    pub more_unparsed: usize,
    pub total_lines: usize,
    pub total_symbols: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Facts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_headings: Option<Lines>,
    pub skipped_symbols: usize,
    pub remaining_symbols: usize,
    pub symbols: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub depth: usize,
    pub signature: String,
    pub truncated_chars: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature_lines: Option<Lines>,
    #[serde(skip)]
    line: String,
}

#[derive(Debug)]
pub struct Listing {
    pub data: OutlineData,
    note: String,
    rest: Option<Resume>,
    first_cut: Option<Resume>,
    _tree: Structure,
    example: Option<String>,
    noun: &'static str,
}

pub fn outline(path: &Path, skip: usize, config: &Config) -> Result<Listing, Error> {
    outline_within(path, skip, &mut Budget::new(config), config)
}

pub(crate) fn outline_within(
    path: &Path,
    skip: usize,
    budget: &mut Budget,
    config: &Config,
) -> Result<Listing, Error> {
    let source = syntax::parse(path)?;
    let total = source.symbols.len();
    if skip > 0 && skip >= total {
        let symbols = plural(total, source.language.noun());
        return Err(Error::new(
            ErrorCode::Usage,
            format!("cannot skip {skip}: '{}' has {symbols}", path.display()),
        ));
    }
    let symbols = entries(&source.symbols[skip..], &source.text, budget, false);
    let shown = skip + symbols.len();
    let first_cut = symbols.iter().zip(&source.symbols[skip..]);
    let mut first_cut = first_cut.filter_map(|(entry, symbol)| {
        let lines = entry.signature_lines?;
        let width = width_of(&source.text, &symbol.signature_range);
        Some(Resume::Signature {
            lines,
            width: (width > config.max_line_len.get()).then_some(width),
        })
    });
    let first_cut = first_cut.next();
    let shares_line = |pair: &&[Entry]| {
        pair[0].start == pair[1].end && pair[1].kind.is_data() && !pair[1].name.is_empty()
    };
    let example = symbols.windows(2).find(shares_line);
    let example = example.map(|pair| pair[1].name.clone());
    Ok(Listing {
        data: OutlineData {
            path: path.to_string_lossy().into_owned(),
            language: source.language.name(),
            encoding: source.encoding.name(),
            encoding_guessed: source.encoding.is_guessed(),
            replacements: source.replacements,
            partial: !source.unparsed.is_empty(),
            unparsed: source.unparsed.lines.clone(),
            more_unparsed: source.unparsed.more,
            total_lines: source.total_lines,
            total_symbols: total,
            table: match &source.tree {
                Structure::Table(facts, _) => Some((**facts).clone()),
                _ => None,
            },
            before_headings: before_headings(&source),
            skipped_symbols: skip,
            remaining_symbols: total - shown,
            symbols,
        },
        note: source.unparsed.header_note(),
        rest: (shown < total).then_some(Resume::Symbols { skip: shown }),
        first_cut,
        example,
        _tree: source.tree,
        noun: source.language.noun(),
    })
}

fn before_headings(source: &syntax::Outline) -> Option<Lines> {
    let first = source.symbols.first()?;
    if first.kind != Kind::Section {
        return None;
    }
    let above = source.text.lines().take(first.start - 1);
    let mut filled = above.zip(1..).filter(|(line, _)| !line.trim().is_empty());
    let (_, start) = filled.next()?;
    let end = filled.last().map_or(start, |(_, end)| end);
    Some(Lines { start, end })
}

fn lines_of(text: &str, range: &Range<usize>) -> Lines {
    let start = text[..range.start].matches('\n').count() + 1;
    let end = start + text[range.clone()].matches('\n').count();
    Lines { start, end }
}

fn width_of(text: &str, range: &Range<usize>) -> usize {
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let lines = text[start..range.end].lines();
    let widths = lines.map(|line| line.chars().count());
    widths.max().unwrap_or_default()
}

fn is_told_by_name(kind: Kind, name: &str) -> bool {
    let first = name.split("::").next().unwrap_or_default();
    if kind == Kind::Config {
        return true;
    }
    let is_apart = first.len() < name.len();
    let is_variable = kind == Kind::Variable && matches!(first, "local" | "var");
    is_apart && (first == kind.name() || is_variable)
}

pub(crate) fn entries<'a>(
    symbols: impl IntoIterator<Item = &'a Symbol>,
    text: &str,
    budget: &mut Budget,
    on_their_own: bool,
) -> Vec<Entry> {
    let entry = |symbol: &Symbol| {
        let name = elide_middle(&symbol.name, MAX_NAME);
        let indent = 2 * symbol.depth.min(MAX_INDENT);
        let label = match symbol.kind {
            Kind::Block => format!("{:indent$}block | ", ""),
            Kind::Section if on_their_own => format!("section {name} | "),
            Kind::Section => String::new(),
            Kind::Column | Kind::Columns => format!("{name} | "),
            kind if kind.is_data() && !on_their_own => format!("{:indent$}", ""),
            Kind::Variable if symbol.signature == symbol.name => {
                let is_told = is_told_by_name(symbol.kind, &name);
                let kind = if is_told { "" } else { "variable " };
                format!("{:indent$}{kind}", "")
            }
            kind if name.is_empty() => format!("{:indent$}{} | ", "", kind.name()),
            kind if is_told_by_name(kind, &name) => {
                let between = if symbol.signature.is_empty() {
                    ""
                } else {
                    " | "
                };
                format!("{:indent$}{name}{between}", "")
            }
            kind if symbol.signature.is_empty() => format!("{:indent$}{} {name}", "", kind.name()),
            kind => format!("{:indent$}{} {name} | ", "", kind.name()),
        };
        let place = match symbol.kind {
            Kind::Column | Kind::Columns => symbol.signature_range.clone(),
            _ => symbol.start..symbol.end,
        };
        let prefix = format!("{}\t", line_range(place.start, place.end));
        let whole = label.clone() + &symbol.signature;
        let shown = budget.admit(prefix.len(), &whole)?;
        let signature = shown.text.get(label.len()..).unwrap_or_default();
        Some(Entry {
            kind: symbol.kind,
            name: name.into_owned(),
            start: symbol.start,
            end: symbol.end,
            depth: symbol.depth,
            signature: signature.to_owned(),
            truncated_chars: symbol.signature.chars().count() - signature.chars().count(),
            signature_lines: (shown.truncated_chars > 0
                && !symbol.kind.is_value()
                && !matches!(symbol.kind, Kind::Section | Kind::Column | Kind::Columns)
                && !symbol.kind.is_data())
            .then(|| lines_of(text, &symbol.signature_range)),
            line: format!("{prefix}{}", shown.to_string().trim_end()),
        })
    };
    symbols.into_iter().map_while(entry).collect()
}

pub(crate) fn push_entries(out: &mut String, entries: &[Entry]) {
    for entry in entries {
        *out += &entry.line;
        out.push('\n');
    }
}

impl Listing {
    pub fn to_text(&self, path: &Path, limits: &Overrides) -> String {
        let mut out = self.header_and_entries();
        self.push_hints(&mut out, path, limits, true);
        out
    }

    pub(crate) fn section(&self, path: &Path, limits: &Overrides) -> String {
        let mut out = self.header_and_entries();
        self.push_hints(&mut out, path, limits, false);
        out
    }

    fn header_and_entries(&self) -> String {
        let data = &self.data;
        let total = data.total_symbols;
        let range = match data.symbols.len() {
            count if count == total && data.table.is_some() => String::new(),
            0 => format!("no {}s", self.noun),
            count if count == total => plural(total, self.noun),
            count => {
                let first = data.skipped_symbols + 1;
                format!("{}s {first}-{} of {total}", self.noun, first + count - 1)
            }
        };
        let table = data.table.as_ref().map(Facts::described);
        let range = match table {
            Some(facts) if range.is_empty() => facts,
            Some(facts) => format!("{facts} | {range}"),
            None => range,
        };
        let before = match &data.before_headings {
            Some(lines) if data.skipped_symbols == 0 => {
                format!(
                    " | text before them: {}",
                    line_range(lines.start, lines.end)
                )
            }
            _ => String::new(),
        };
        let mut out = format!(
            "{} | {} | {range}{before}{}{}{}\n",
            header_path(&data.path),
            plural(data.total_lines, "line"),
            encoding_cell(&data.encoding, data.encoding_guessed, data.replacements),
            self.note,
            self.truncation_note(),
        );
        push_entries(&mut out, &data.symbols);
        out
    }

    fn truncation_note(&self) -> String {
        let is_cut = |entry: &&Entry| entry.signature_lines.is_some();
        match self.data.symbols.iter().filter(is_cut).count() {
            count if count > 0 && self.rest.is_none() => {
                format!(" | {} cut", plural(count, "signature"))
            }
            _ => truncation_note(self.rest.is_some()).to_owned(),
        }
    }

    fn push_hints(&self, out: &mut String, path: &Path, limits: &Overrides, says_next: bool) {
        let mut hint = |label: &str, resume: &Resume| {
            if let Some(command) = command_line(&resume.args(path, limits)) {
                let _ = writeln!(out, "{label}: {command}");
            }
        };
        if let Some(rest) = self.rest.as_ref().filter(|_| says_next) {
            hint("next", rest);
        }
        if let Some(first) = &self.first_cut {
            hint("full signature", first);
        }
        let cut = self.data.symbols.iter();
        let others: Vec<Lines> = cut
            .filter_map(|entry| entry.signature_lines)
            .skip(1)
            .collect();
        if let Some(example) = &self.example
            && let Some(command) = command_line(&part_args(path, example))
        {
            let _ = writeln!(out, "read one: {command}");
        }
        if let Some(facts) = &self.data.table
            && facts.rows > 0
        {
            let mut args = vec!["ard".into(), "symbol".into(), operand(path)];
            args.extend(facts.example().iter().map(OsString::from));
            if let Some(command) = command_line(&args) {
                let _ = writeln!(out, "values of columns: {command}");
            }
        }
        if !others.is_empty() {
            let (shown, more) = others.split_at(others.len().min(MAX_CUT_SHOWN));
            let lines = list_lines(shown, more.len());
            let _ = writeln!(out, "other cut signatures: lines {lines}");
        }
    }

    pub(crate) fn next_skip(&self) -> Option<usize> {
        match self.rest {
            Some(Resume::Symbols { skip }) => Some(skip),
            _ => None,
        }
    }

    pub fn to_envelope(&self, path: &Path, limits: &Overrides) -> Envelope<&OutlineData> {
        let next = self.rest.as_ref().map(|next| next.args(path, limits));
        let envelope = Envelope::success("outline", &self.data);
        match next {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
    }
}
