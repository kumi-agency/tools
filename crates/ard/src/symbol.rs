use std::ffi::OsString;
use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::budget::{Budget, elide_middle};
use crate::config::{Config, Overrides};
use crate::content::Content;
use crate::errors::{Lines, Unparsed};
use crate::language::Language;
use crate::model::{Envelope, Error, ErrorCode};
use crate::outline::{Entry, entries, push_entries};
use crate::reader::{self, ReadData, Reading, Span, encoding_cell, header_path};
use crate::reader::{line_range, plural, push_end_of_code, truncation_note};
use crate::resume::{command_line, json_args, operand, outline_args};
use crate::similar;
use crate::syntax::{self, Kind, Outline, Structure, Symbol};
use crate::table::select;

const MAX_SUGGESTIONS: usize = 5;
const MAX_HEADER_NAME: usize = 120;
const MAX_DECLARATIONS: usize = 5;

#[derive(Debug, Serialize)]
pub struct SymbolData {
    pub language: &'static str,
    pub partial: bool,
    pub unparsed: Vec<Lines>,
    pub more_unparsed: usize,
    pub symbol: Position,
    pub declarations: Vec<Lines>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<Elsewhere>,
    #[serde(flatten)]
    pub text: ReadData,
}

#[derive(Debug, Serialize)]
pub struct Position {
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Columns>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Columns {
    pub start: usize,
    pub end: usize,
}

impl Columns {
    fn of(range: &Range<usize>, text: &str, config: &Config) -> Option<Self> {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let rest = &text[range.end..];
        let end = range.end + rest.find('\n').unwrap_or(rest.len());
        let is_long = text[start..end].chars().count() > config.max_line_len.get();
        let before = text[start..range.start].chars().count();
        let part = &text[range.clone()];
        (is_long && !part.is_empty() && !part.contains('\n')).then(|| Self {
            start: before + 1,
            end: before + part.chars().count(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Elsewhere {
    pub path: String,
    #[serde(flatten)]
    pub symbol: Position,
}

#[derive(Debug)]
pub(crate) struct Pick {
    pub path: PathBuf,
    pub language: Language,
    pub unparsed: Unparsed,
    pub symbol: Position,
    pub part: Option<Lines>,
    pub declarations: Vec<Lines>,
    pub elsewhere: Vec<Elsewhere>,
}

#[derive(Debug)]
pub struct Extract {
    pick: Pick,
    reading: Reading,
}

#[derive(Debug, Serialize)]
pub struct Choices {
    pub path: String,
    pub partial: bool,
    pub unparsed: Vec<Lines>,
    pub more_unparsed: usize,
    pub candidates: Vec<Entry>,
    pub suggestions: Vec<String>,
    #[serde(skip)]
    left_out: usize,
    #[serde(skip)]
    noun: &'static str,
    #[serde(skip)]
    command: Vec<OsString>,
    #[serde(skip)]
    rest: Vec<OsString>,
    #[serde(skip)]
    file: PathBuf,
}

#[derive(Debug)]
pub struct NotFound {
    pub error: Error,
    pub choices: Option<Box<Choices>>,
}

impl NotFound {
    pub(crate) fn of_command(mut self, command: &[OsString]) -> Self {
        if let Some(choices) = &mut self.choices {
            choices.command = command.to_vec();
        }
        self
    }
}

impl NotFound {
    pub(crate) fn with_rest<'a>(mut self, rest: impl Iterator<Item = &'a str>) -> Self {
        if let Some(choices) = &mut self.choices {
            choices.rest.extend(rest.map(OsString::from));
        }
        self
    }
}

impl From<Error> for NotFound {
    fn from(error: Error) -> Self {
        Self {
            error,
            choices: None,
        }
    }
}

pub fn symbol(
    path: &Path,
    name: &str,
    line: Option<usize>,
    config: &Config,
) -> Result<Extract, NotFound> {
    let mut content = Content::open(path)?;
    let source = syntax::parse_content(path, &mut content)?;
    let pick = pick(&source, path, name, line, config)?;
    let (extract, _) = pick.read_open(&mut content, Budget::new(config), config)?;
    Ok(extract)
}

pub(crate) fn pick(
    source: &Outline,
    path: &Path,
    name: &str,
    line: Option<usize>,
    config: &Config,
) -> Result<Pick, NotFound> {
    let query = Name::new(name, source.language);
    let noun = source.language.noun();
    let parts = match &source.tree {
        Structure::Data(parts) => Some(parts),
        _ => None,
    };
    let found = parts.map(|parts| parts.find(&source.text, name));
    let Found { matches, selected } = match &found {
        Some(found) => {
            let matches: Vec<&Symbol> = found.iter().collect();
            let selected = match line {
                Some(line) => innermost(&matches, line),
                None => matches.clone(),
            };
            Found { matches, selected }
        }
        None => find(&source.symbols, &query, line),
    };
    let choices = |candidates: &[&Symbol], suggestions: Vec<String>| {
        let shown = entries(
            candidates.iter().copied(),
            &source.text,
            &mut Budget::new(config),
            true,
        );
        Some(Box::new(Choices {
            path: path.to_string_lossy().into_owned(),
            partial: !source.unparsed.is_empty(),
            unparsed: source.unparsed.lines.clone(),
            more_unparsed: source.unparsed.more,
            left_out: candidates.len() - shown.len(),
            candidates: shown,
            suggestions,
            noun,
            command: vec!["ard".into(), "symbol".into(), operand(path)],
            rest: Vec::new(),
            file: path.to_path_buf(),
        }))
    };
    let shown_path = path.display();
    if matches.is_empty() {
        let names = source.symbols.iter();
        let names = names.filter(|symbol| symbol.kind != Kind::Block);
        let names = names.map(|symbol| symbol.name.as_str());
        let similar = match parts {
            Some(parts) => parts.similar(&source.text, name, MAX_SUGGESTIONS),
            None => similar::closest_names(query.last(), names, MAX_SUGGESTIONS)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        };
        let mut message = format!("no {noun} '{name}' in '{shown_path}'");
        if !source.unparsed.is_empty() {
            let lines = source.unparsed.describe();
            message += &format!(", but {lines} could not be parsed, which can hide symbols");
        }
        return Err(NotFound {
            error: Error::new(ErrorCode::NotFound, message),
            choices: choices(&[], similar),
        });
    }
    let (Some(first), Some(last)) = (selected.first(), selected.last()) else {
        let line = line.unwrap_or_default();
        return Err(NotFound {
            error: Error::new(
                ErrorCode::NotFound,
                format!("no {noun} '{name}' in '{shown_path}' holds line {line}"),
            ),
            choices: choices(&matches, Vec::new()),
        });
    };
    let same_lines = |symbol: &&Symbol| match parts {
        Some(_) => symbol.signature_range == last.signature_range,
        None => (symbol.start, symbol.end) == (last.start, last.end),
    };
    if !selected.iter().all(same_lines) {
        return Err(NotFound {
            error: Error::new(
                ErrorCode::Ambiguous,
                format!(
                    "'{name}' is the name of {} in '{shown_path}'",
                    plural(selected.len(), noun)
                ),
            ),
            choices: choices(&selected, Vec::new()),
        });
    }
    let declarations = matches.iter().filter(|other| {
        other.is_declaration && other.name == first.name && other.start != first.start
    });
    let others = matches.iter().filter(|other| {
        source.language == Language::Sql
            && line.is_none()
            && !selected.iter().any(|one| std::ptr::eq(*one, **other))
    });
    let elsewhere = others.map(|other| Elsewhere {
        path: path.to_string_lossy().into_owned(),
        symbol: Position::of(other),
    });
    let elsewhere = elsewhere.collect();
    let mut position = Position::of(first);
    if parts.is_some() {
        position.columns = Columns::of(&first.signature_range, &source.text, config);
        if position.columns.is_some() {
            position.start = position.end;
        }
    }
    Ok(Pick {
        path: path.to_path_buf(),
        language: source.language,
        unparsed: source.unparsed.clone(),
        declarations: declarations
            .map(|other| Lines {
                start: other.start,
                end: other.end,
            })
            .collect(),
        symbol: position,
        part: None,
        elsewhere,
    })
}

impl Position {
    pub(crate) fn of(symbol: &Symbol) -> Self {
        Self {
            kind: symbol.kind,
            name: symbol.name.clone(),
            start: symbol.start,
            end: symbol.end,
            columns: None,
        }
    }
}

impl Pick {
    pub(crate) fn of_row(path: &Path, language: Language, lines: Lines) -> Self {
        Self {
            path: path.to_path_buf(),
            language,
            unparsed: Unparsed::default(),
            symbol: Position {
                kind: Kind::Row,
                name: String::new(),
                start: lines.start,
                end: lines.end,
                columns: None,
            },
            part: None,
            declarations: Vec::new(),
            elsewhere: Vec::new(),
        }
    }

    pub(crate) fn span(&self) -> Span {
        let whole = Lines {
            start: self.symbol.start,
            end: self.symbol.end,
        };
        let Lines { start, end } = self.part.unwrap_or(whole);
        Span {
            start,
            end: Some(end),
        }
    }

    pub(crate) fn read(self, budget: Budget, config: &Config) -> Result<(Extract, Budget), Error> {
        let mut content = Content::open(&self.path)?;
        self.read_open(&mut content, budget, config)
    }

    fn read_open(
        self,
        content: &mut Content,
        budget: Budget,
        config: &Config,
    ) -> Result<(Extract, Budget), Error> {
        let (reading, budget) = match self.symbol.columns {
            _ if self.symbol.kind == Kind::Row => {
                let lines = Lines {
                    start: self.symbol.start,
                    end: self.symbol.end,
                };
                select::read_row(&self.path, content, lines, budget, config)?
            }
            Some(Columns { start, end }) => reader::read_columns(
                &self.path,
                content,
                self.symbol.start,
                start..=end,
                budget,
                config,
            )?,
            None => reader::read_open(&self.path, content, &[self.span()], budget, config)?,
        };
        let extract = Extract {
            pick: self,
            reading,
        };
        Ok((extract, budget))
    }
}

#[derive(Debug)]
pub struct Found<'a> {
    pub matches: Vec<&'a Symbol>,
    pub selected: Vec<&'a Symbol>,
}

pub fn find<'a>(symbols: &'a [Symbol], query: &Name, line: Option<usize>) -> Found<'a> {
    let whole = symbols.iter().filter(|symbol| symbol.kind != Kind::Block);
    let mut matches = query.among(whole, |symbol| &symbol.name);
    let holds = |symbol: &&Symbol| line.is_none_or(|line| symbol.holds(line));
    if !matches.iter().any(holds) {
        let blocks = symbols.iter();
        let blocks = blocks.filter(|symbol| symbol.kind == Kind::Block);
        matches.extend(query.among(blocks, |block| &block.name));
    }
    let selected = match line {
        Some(line) => innermost(&matches, line),
        None => without_secondary(&matches),
    };
    Found { matches, selected }
}

#[derive(Debug)]
pub struct Name {
    text: String,
    is_absolute: bool,
    ignores_case: bool,
    titles: Option<[String; 2]>,
}

impl Name {
    pub fn new(name: &str, language: Language) -> Self {
        let mut text = name.trim().replace("::", ".");
        if language == Language::Ruby {
            text = text.replace('#', ".");
        }
        let is_absolute = text.starts_with('.');
        let mut titles = None;
        if language.is_markdown() {
            name.trim().trim_start_matches("::").clone_into(&mut text);
            titles = Some([text.clone(), without_markup(&text)]);
        }
        Self {
            text: text.trim_start_matches('.').to_owned(),
            ignores_case: language == Language::Sql,
            is_absolute: is_absolute && (titles.is_none() || name.trim().starts_with("::")),
            titles,
        }
    }

    pub fn among<T>(&self, items: impl Iterator<Item = T>, name_of: impl Fn(&T) -> &str) -> Vec<T> {
        let ranked = items.filter_map(|item| Some((self.rank(name_of(&item))?, item)));
        let ranked: Vec<(usize, T)> = ranked.collect();
        let best = ranked.iter().map(|(rank, _)| *rank).min();
        let ranked = ranked.into_iter();
        let ranked = ranked.filter(|(rank, _)| Some(*rank) == best);
        ranked.map(|(_, item)| item).collect()
    }

    fn rank(&self, name: &str) -> Option<usize> {
        let Some(titles) = &self.titles else {
            let ignoring_case = || {
                let lower = Self {
                    text: self.text.to_lowercase(),
                    titles: None,
                    ..*self
                };
                (self.ignores_case && lower.ends(&name.to_lowercase())).then_some(1)
            };
            return self.ends(name).then_some(0).or_else(ignoring_case);
        };
        let ranks = titles.iter().filter(|title| !title.is_empty());
        let ranks = ranks.filter_map(|title| {
            let is_end = |name: &str, title: &str| {
                let before = name.strip_suffix(title);
                before.is_some_and(|before| {
                    before.is_empty() || (!self.is_absolute && before.ends_with("::"))
                })
            };
            if is_end(name, title) {
                return Some(0);
            }
            let (name, title) = (name.to_lowercase(), title.to_lowercase());
            if is_end(&name, &title) {
                return Some(1);
            }
            let parts: Vec<&str> = name.split("::").collect();
            let wanted: Vec<&str> = title.split("::").collect();
            let fits = if self.is_absolute {
                parts.len() == wanted.len()
            } else {
                parts.len() >= wanted.len()
            };
            let mut pairs = parts.iter().rev().zip(wanted.iter().rev());
            (fits && pairs.all(|(part, wanted)| starts_heading(part, wanted))).then_some(2)
        });
        ranks.min()
    }

    pub fn matches(&self, name: &str) -> bool {
        self.rank(name) == Some(0)
    }

    fn ends(&self, name: &str) -> bool {
        let name = name.replace("::", ".");
        let before = name.strip_suffix(self.text.as_str());
        !self.text.is_empty()
            && before.is_some_and(|before| {
                before.is_empty() || (!self.is_absolute && before.ends_with('.'))
            })
    }

    pub fn last(&self) -> &str {
        match &self.titles {
            Some([_, title]) => title.rsplit("::").next().unwrap_or_default(),
            None => self.text.rsplit('.').next().unwrap_or_default(),
        }
    }
}

fn without_markup(name: &str) -> String {
    #[cfg(feature = "markdown")]
    return name
        .split("::")
        .map(crate::markdown::title_of)
        .collect::<Vec<_>>()
        .join("::");
    #[cfg(not(feature = "markdown"))]
    name.to_owned()
}

fn starts_heading(heading: &str, start: &str) -> bool {
    let after = |heading: &str| heading.strip_prefix(start).map(str::to_owned);
    let rest = after(heading).or_else(|| after(heading.strip_prefix('[')?));
    let Some(rest) = rest.filter(|_| !start.is_empty()) else {
        return false;
    };
    let mut rest = rest.chars();
    match rest.next() {
        Some('.') => rest.next().is_none_or(char::is_whitespace),
        Some(next) => !next.is_alphanumeric() && !matches!(next, '-' | '_'),
        None => true,
    }
}

fn innermost<'a>(matches: &[&'a Symbol], line: usize) -> Vec<&'a Symbol> {
    let holding = matches.iter().filter(|symbol| symbol.holds(line));
    let length = |symbol: &&Symbol| symbol.end - symbol.start;
    let smallest = holding.clone().map(&length).min();
    holding
        .filter(|symbol| Some(length(symbol)) == smallest)
        .copied()
        .collect()
}

pub(crate) fn without_secondary<'a>(matches: &[&'a Symbol]) -> Vec<&'a Symbol> {
    let is_addition = |symbol: &Symbol| {
        matches!(
            symbol.kind,
            Kind::Alter | Kind::Extension | Kind::Impl | Kind::Rows
        )
    };
    let is_secondary = |symbol: &Symbol| {
        let owner = symbol.name.rsplit_once("::");
        matches.iter().any(|other| {
            (is_addition(symbol) && !is_addition(other))
                || (symbol.is_declaration && !other.is_declaration && other.name == symbol.name)
                || owner.is_some_and(|(owner, name)| {
                    other.name == owner && owner.rsplit("::").next() == Some(name)
                })
        })
    };
    let primary = matches.iter().filter(|symbol| !is_secondary(symbol));
    primary.copied().collect()
}

impl Extract {
    pub fn to_text(&self, path: &Path, limits: &Overrides) -> String {
        let mut out = self.header();
        self.reading.push_body(&mut out, path, limits);
        self.push_places(&mut out, self.reading.hidden.is_empty(), limits);
        out
    }

    pub(crate) fn push_section(&self, out: &mut String, limits: &Overrides) {
        *out += &self.header();
        let has_hints = self
            .reading
            .push_lines_and_cuts(out, &self.pick.path, limits);
        self.push_places(out, !has_hints, limits);
    }

    pub(crate) fn rest(&self) -> &[Span] {
        &self.reading.rest
    }

    pub(crate) fn path(&self) -> &Path {
        &self.pick.path
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.reading.data.lines.is_empty()
    }

    pub(crate) fn into_pick(self) -> Pick {
        self.pick
    }

    pub(crate) fn first_cut(&self, limits: &Overrides) -> Option<Vec<OsString>> {
        let first = self.reading.hidden.first();
        first.map(|first| first.args(&self.pick.path, limits))
    }

    fn header(&self) -> String {
        let (symbol, data) = (&self.pick.symbol, &self.reading.data);
        let name = match elide_middle(&symbol.name, MAX_HEADER_NAME) {
            name if name.is_empty() => String::new(),
            name => format!(" {name}"),
        };
        let of = if symbol.start < data.start || data.end < symbol.end {
            format!(" of {}-{}", symbol.start, symbol.end)
        } else {
            String::new()
        };
        let columns = symbol.columns.map_or_else(String::new, |columns| {
            format!(", columns {}", line_range(columns.start, columns.end))
        });
        format!(
            "{}:{}{of} | {}{name}{}{}{}\n",
            header_path(&data.path),
            line_range(data.start, data.end) + &columns,
            symbol.kind.name(),
            encoding_cell(&data.encoding, data.encoding_guessed, data.replacements),
            self.pick.unparsed.header_note(),
            truncation_note(!self.reading.hidden.is_empty()),
        )
    }

    fn push_places(&self, out: &mut String, is_behind_code: bool, limits: &Overrides) {
        let Pick {
            declarations,
            elsewhere,
            ..
        } = &self.pick;
        if is_behind_code && !(declarations.is_empty() && elsewhere.is_empty()) {
            push_end_of_code(out, limits);
        }
        let more = |count: usize| match count.saturating_sub(MAX_DECLARATIONS) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        if !declarations.is_empty() {
            let shown = declarations.iter().take(MAX_DECLARATIONS);
            let lines: Vec<String> = shown
                .map(|lines| format!("{}-{}", lines.start, lines.end))
                .collect();
            let more = more(declarations.len());
            let _ = writeln!(out, "also declared at: {}{more}", lines.join(", "));
        }
        if !elsewhere.is_empty() {
            let shown = elsewhere.iter().take(MAX_DECLARATIONS);
            let places: Vec<String> = shown
                .map(|Elsewhere { path, symbol }| {
                    let lines = line_range(symbol.start, symbol.end);
                    format!("{}:{lines} {}", header_path(path), symbol.kind.name())
                })
                .collect();
            let more = more(elsewhere.len());
            let _ = writeln!(out, "see also: {}{more}", places.join(", "));
        }
    }

    pub fn to_envelope(self, path: &Path, limits: &Overrides) -> Envelope<SymbolData> {
        let next = self.reading.hidden.first();
        let next = next.map(|next| next.args(path, limits));
        let envelope = Envelope::success("symbol", SymbolData::from(self));
        match next {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
    }
}

impl From<Extract> for SymbolData {
    fn from(Extract { pick, reading }: Extract) -> Self {
        Self {
            language: pick.language.name(),
            partial: !pick.unparsed.is_empty(),
            unparsed: pick.unparsed.lines,
            more_unparsed: pick.unparsed.more,
            symbol: pick.symbol,
            declarations: pick.declarations,
            elsewhere: pick.elsewhere,
            text: reading.data,
        }
    }
}

impl Choices {
    fn select_args(&self, entry: &Entry, name: &str) -> Vec<OsString> {
        let mut args = self.command.clone();
        if entry.kind.is_data() {
            args.push(entry.name.as_str().into());
        } else {
            args.extend([name.into(), "--line".into()]);
            args.push(entry.start.to_string().into());
        }
        args.extend_from_slice(&self.rest);
        args
    }

    pub fn to_text(&self, name: &str) -> String {
        let mut out = String::new();
        push_entries(&mut out, &self.candidates);
        if !self.suggestions.is_empty() {
            let shown = self.suggestions.iter().map(|name| match self.noun {
                "section" => command_line(&[name.into()]).unwrap_or_else(|| name.clone()),
                _ => name.clone(),
            });
            let shown: Vec<String> = shown.collect();
            let _ = writeln!(out, "similar: {}", shown.join(", "));
        }
        if let Some(first) = self.candidates.first()
            && let Some(command) = command_line(&self.select_args(first, name))
        {
            let _ = writeln!(out, "select one: {command}");
        }
        if (self.left_out > 0 || self.candidates.is_empty())
            && let Some(command) = command_line(&outline_args(&self.file))
        {
            let left_out = match self.left_out {
                0 => String::new(),
                count => format!("{count} more | "),
            };
            let _ = writeln!(out, "{left_out}all {}s: {command}", self.noun);
        }
        out
    }

    pub fn to_envelope(self, command: &'static str, error: Error) -> Envelope<Self> {
        let is_truncated = self.left_out > 0;
        let outline = outline_args(&self.file);
        let envelope = Envelope::failure_with(command, error, self);
        if is_truncated {
            envelope.truncated(json_args(&outline))
        } else {
            envelope
        }
    }
}
