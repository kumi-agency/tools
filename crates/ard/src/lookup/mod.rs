pub mod lines;
pub mod of_tests;
mod words;

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::budget::{Budget, elide_middle};
use crate::config::{Config, Overrides};
use crate::encoding;
use crate::errors::{Lines, Unparsed};
use crate::files::{Filter, in_parallel, shown_path, walk};
use crate::language::Language;
use crate::model::{Envelope, Error, ErrorCode};
use crate::places::{self, Place};
use crate::reader::{header_path, line_range, plural};
use crate::resume::{command_line, json_args, operand, push_limits, symbol_args};
use crate::similar::Wanted;
use crate::symbol::{
    Choices, Elsewhere, Extract, Name, NotFound, Pick, Position, SymbolData, find, pick,
    without_secondary,
};
use crate::syntax::{self, Kind, Symbol};

use words::Words;

const MAX_SUGGESTIONS: usize = 5;
const MAX_SIMILAR_WORDS: usize = 30;
const MAX_SIMILAR_FILES: usize = 200;
const MAX_NAME: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub path: Option<PathBuf>,
    pub names: Vec<String>,
    pub line: Option<usize>,
    pub skip: usize,
    pub filter: Filter,
    pub directory_last: bool,
}

impl Request {
    pub fn parse(args: &[OsString]) -> Result<Self, Error> {
        let usage = |message: String| Error::new(ErrorCode::Usage, message);
        let (path, names) = match args {
            [] => return Err(usage("the name of a symbol is missing".to_owned())),
            [one] => {
                if looks_like_path(one) {
                    let path = Path::new(one);
                    let shown = path.display();
                    let mut message = format!("'{shown}' is a path; add the name of a symbol");
                    if let Some(command) = command_line(&crate::resume::outline_args(path)) {
                        message += &format!(", or list all with '{command}'");
                    }
                    return Err(usage(message));
                }
                (None, args)
            }
            [first, rest @ ..] => {
                if looks_like_path(first) || fs::metadata(first).is_ok() {
                    (Some(PathBuf::from(first)), rest)
                } else if let [names @ .., last] = args
                    && can_only_be_path(last)
                {
                    (Some(PathBuf::from(last)), names)
                } else {
                    (None, args)
                }
            }
        };
        let name = |name: &OsString| {
            let name = name.to_str().map(str::to_owned);
            name.ok_or_else(|| usage("the name of a symbol is not valid Unicode".to_owned()))
        };
        Ok(Self {
            path,
            names: names.iter().map(name).collect::<Result<_, _>>()?,
            ..Self::default()
        })
    }

    pub fn with_directory_last(mut self, config: &Config) -> Self {
        let Some((last, names)) = self.names.split_last() else {
            return self;
        };
        if self.path.is_some() || names.is_empty() || !Path::new(last).is_dir() {
            return self;
        }
        let alone = Self {
            names: vec![last.clone()],
            skip: 0,
            ..self.clone()
        };
        let found = in_tree(&alone, config).ok().and_then(|mut one| one.pop());
        match found {
            Some(Err(missing)) if missing.error.code == ErrorCode::NotFound => {
                self.path = self.names.pop().map(PathBuf::from);
            }
            _ => self.directory_last = true,
        }
        self
    }

    pub fn directory_note(&self) -> Option<String> {
        let (last, names) = self.names.split_last()?;
        let mut command = vec!["ard".into(), "symbol".into(), operand(Path::new(last))];
        command.extend(names.iter().map(OsString::from));
        let command = command_line(&command).filter(|_| self.directory_last)?;
        Some(format!(
            "note: '{last}' was taken for the name of a symbol; to look in the directory: \
             {command}\n"
        ))
    }

    pub fn file(&self) -> Option<&Path> {
        self.path.as_deref().filter(|path| !path.is_dir())
    }

    fn root(&self) -> &Path {
        self.path.as_deref().unwrap_or(Path::new("."))
    }

    fn args(&self, name: &str, filter: Filter) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["ard".into(), "symbol".into()];
        args.extend(self.path.as_deref().map(operand));
        args.push(name.into());
        args.extend(filter.options().map(OsString::from));
        args
    }

    fn next_args(&self, name: &str, skip: usize, limits: &Overrides) -> Vec<OsString> {
        let mut args = self.args(name, self.filter);
        push_limits(&mut args, limits);
        args.extend(["--skip".into(), skip.to_string().into()]);
        args
    }
}

fn looks_like_path(arg: &OsStr) -> bool {
    let is_operator = arg.to_str().is_some_and(|arg| arg.contains("operator"));
    let is_separator = |byte: &u8| *byte == b'/' || (cfg!(windows) && *byte == b'\\');
    let has_separator = arg.as_encoded_bytes().iter().any(is_separator);
    (has_separator && !is_operator) || Language::is_told_by(Path::new(arg))
}

fn can_only_be_path(arg: &OsStr) -> bool {
    let is_separator = |byte: &u8| *byte == b'/' || (cfg!(windows) && *byte == b'\\');
    let ends_as_directory = arg.as_encoded_bytes().last().is_some_and(is_separator);
    looks_like_path(arg)
        && (ends_as_directory || Language::is_told_by(Path::new(arg)) || fs::metadata(arg).is_ok())
}

pub fn is_name_before_file(first: &OsStr, second: &OsStr) -> bool {
    !looks_like_path(first) && fs::symlink_metadata(first).is_err() && can_only_be_path(second)
}

#[derive(Debug)]
pub struct Missing {
    pub name: String,
    pub error: Error,
    data: Option<MissingData>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum MissingData {
    InFile(Box<Choices>),
    InTree(Box<Candidates>),
}

#[derive(Debug, Serialize)]
pub struct Candidates {
    pub path: String,
    pub candidates: Vec<Candidate>,
    pub total_candidates: usize,
    pub skipped: usize,
    pub remaining: usize,
    pub similar: Vec<Candidate>,
    pub files_with_name: usize,
    pub has_ignored_files: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub path: String,
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub signature: String,
    pub truncated_chars: usize,
    #[serde(skip)]
    file: PathBuf,
    #[serde(skip)]
    is_overload: bool,
}

impl Candidate {
    fn of(file: &Path, symbol: &Symbol, config: &Config) -> Self {
        let signature = crate::budget::clip_line(&symbol.signature, config.max_line_len.get());
        Self {
            path: file.to_string_lossy().into_owned(),
            kind: symbol.kind,
            name: elide_middle(&symbol.name, MAX_NAME).into_owned(),
            start: symbol.start,
            end: symbol.end,
            truncated_chars: signature.truncated_chars,
            signature: signature.text.to_owned(),
            file: file.to_path_buf(),
            is_overload: false,
        }
    }

    fn place(&self) -> String {
        let path = crate::reader::path_on_one_line(&self.path);
        format!("{path}:{}", line_range(self.start, self.end))
    }
}

#[derive(Debug)]
enum Answer {
    Found(Box<Extract>),
    NotReached(Box<Pick>),
    Missing(Box<Missing>),
}

#[derive(Debug)]
pub struct Answers {
    answers: Vec<(String, Answer)>,
    rest: Vec<Place>,
    is_single: bool,
}

pub fn lookup(request: &Request, config: &Config) -> Result<Answers, Error> {
    if request.line.is_some() && (request.file().is_none() || request.names.len() > 1) {
        return Err(Error::new(
            ErrorCode::Usage,
            "--line selects among the symbols of one name in one file; name the file as well",
        ));
    }
    let is_empty = |name: &&String| name.trim_matches([' ', ':', '.']).is_empty();
    if let Some(name) = request.names.iter().find(is_empty) {
        let message = format!("'{name}' is no name of a symbol");
        return Err(Error::new(ErrorCode::Usage, message));
    }
    let picks = match request.file() {
        Some(path) => {
            let source = syntax::parse(path)?;
            let names = request.names.iter();
            names
                .map(|name| {
                    let picked = pick(&source, path, name, request.line, config);
                    picked.map_err(|NotFound { error, choices }| Missing {
                        name: name.clone(),
                        error,
                        data: choices.map(MissingData::InFile),
                    })
                })
                .collect()
        }
        None => in_tree(request, config)?,
    };
    read_all(request.names.iter().cloned().zip(picks), config)
}

fn read_all(
    picks: impl Iterator<Item = (String, Result<Pick, Missing>)>,
    config: &Config,
) -> Result<Answers, Error> {
    let mut budget = Budget::new(config);
    let mut answers = Vec::new();
    let mut rest: Vec<Place> = Vec::new();
    for (name, picked) in picks {
        let answer = match picked {
            Err(missing) => Answer::Missing(Box::new(missing)),
            Ok(pick) if budget.is_exhausted() => {
                rest.push(place_of(&pick));
                Answer::NotReached(Box::new(pick))
            }
            Ok(pick) => {
                let place = place_of(&pick);
                let (extract, left) = pick.read(budget.clone(), config)?;
                budget = left;
                if extract.is_empty() {
                    rest.push(place);
                    Answer::NotReached(Box::new(extract.into_pick()))
                } else {
                    if !extract.rest().is_empty() {
                        rest.push(Place {
                            spans: extract.rest().to_vec(),
                            ..place
                        });
                    }
                    Answer::Found(Box::new(extract))
                }
            }
        };
        answers.push((name, answer));
    }
    Ok(Answers {
        is_single: answers.len() == 1,
        answers,
        rest,
    })
}

fn place_of(pick: &Pick) -> Place {
    Place {
        path: pick.path.clone(),
        spans: vec![pick.span()],
    }
}

struct Scan {
    path: PathBuf,
    language: Language,
    unparsed: Unparsed,
    holds: Vec<bool>,
    symbols: Vec<Vec<Symbol>>,
}

fn in_tree(request: &Request, config: &Config) -> Result<Vec<Result<Pick, Missing>>, Error> {
    let root = request.root();
    fs::read_dir(root).map_err(|error| crate::reader::cannot_read(root, &error))?;
    let files = source_files(root, request.filter);
    let words: Vec<Words> = request.names.iter().map(|name| Words::of(name)).collect();
    let scans = in_parallel(&files, |path| scan(path, &request.names, &words));
    let scans: Vec<Scan> = scans.into_iter().flatten().collect();
    let names = request.names.iter().enumerate();
    let picks = names.map(|(index, name)| {
        let picked = select(index, name, &scans, &files, request, config);
        picked.map_err(|mut missing| {
            let is_missing = missing.error.code == ErrorCode::NotFound;
            if is_missing && request.names.len() > 1 && Path::new(name).is_dir() {
                missing.error.message +=
                    "; it is a directory, but one path can be given, as the first argument";
            }
            missing
        })
    });
    Ok(picks.collect())
}

fn ignores_files(request: &Request, listed: usize) -> bool {
    let all = Filter {
        no_ignore: true,
        ..request.filter
    };
    let is_source = |entry: &ignore::DirEntry| {
        entry.file_type().is_some_and(|kind| kind.is_file())
            && Language::with_symbols(entry.path()).is_ok()
    };
    !request.filter.no_ignore && {
        let files = walk(request.root(), all).build().filter_map(Result::ok);
        files.filter(is_source).take(listed + 1).count() > listed
    }
}

fn source_files(root: &Path, filter: Filter) -> Vec<PathBuf> {
    let mut walk = walk(root, filter);
    walk.sort_by_file_name(|a, b| a.cmp(b));
    let entries = walk.build().filter_map(Result::ok);
    let files = entries.filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()));
    let files = files.map(|entry| shown_path(entry.path()).to_path_buf());
    files
        .filter(|path| Language::with_symbols(path).is_ok())
        .collect()
}

fn scan(path: &Path, names: &[String], words: &[Words]) -> Option<Scan> {
    let language = Language::of(path)?;
    let held = words::search(words, &read(path)?, language)?;
    let Some(text) = held.text else {
        return Some(Scan {
            path: path.to_path_buf(),
            language,
            unparsed: Unparsed::default(),
            symbols: vec![Vec::new(); names.len()],
            holds: held.names,
        });
    };
    let parsed = syntax::parse_text(path, &text).ok()?;
    let symbols = names.iter().zip(&held.definitions).map(|(name, holds)| {
        if !holds {
            return Vec::new();
        }
        let query = Name::new(name, parsed.language);
        let found = find(&parsed.symbols, &query, None).matches.into_iter();
        let found =
            found.filter(|symbol| symbol.kind != Kind::Section || query.matches(&symbol.name));
        found.cloned().collect()
    });
    Some(Scan {
        path: path.to_path_buf(),
        language: parsed.language,
        symbols: symbols.collect(),
        unparsed: parsed.unparsed(&text),
        holds: held.names,
    })
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let is_small = fs::metadata(path).ok()?.len() <= syntax::MAX_BYTES;
    is_small.then(|| fs::read(path).ok()).flatten()
}

fn is_code(path: &Path) -> bool {
    Language::of(path).is_some_and(Language::is_code)
}

fn select(
    index: usize,
    name: &str,
    scans: &[Scan],
    files: &[PathBuf],
    request: &Request,
    config: &Config,
) -> Result<Pick, Missing> {
    let found = scans.iter().flat_map(|scan| {
        let symbols = scan.symbols[index].iter();
        symbols.map(move |symbol| (scan, symbol))
    });
    let mut found: Vec<(&Scan, &Symbol)> = found.collect();
    let class = |(scan, symbol): &(&Scan, &Symbol)| match symbol.kind {
        _ if scan.language.is_secondary() => 1,
        Kind::Section => 2,
        Kind::Block => 3,
        _ => 0,
    };
    let first_class = found.iter().map(class).min();
    let in_secondary = found.iter().filter(|one| class(one) == 1).copied();
    let in_secondary: Vec<(&Scan, &Symbol)> =
        in_secondary.filter(|_| first_class == Some(0)).collect();
    found.retain(|one| Some(class(one)) == first_class);
    let symbols: Vec<&Symbol> = found.iter().map(|(_, symbol)| *symbol).collect();
    let selected = without_secondary(&symbols);
    let is_selected = |symbol: &Symbol| selected.iter().any(|one| std::ptr::eq(*one, symbol));
    let (primary, others): (Vec<_>, Vec<_>) =
        found.iter().partition(|(_, symbol)| is_selected(symbol));
    let lines = |(scan, symbol): &(&Scan, &Symbol)| (scan.path.clone(), symbol.start, symbol.end);
    let missing = |code, message: String, data: Candidates| Missing {
        name: name.to_owned(),
        error: Error::new(code, message),
        data: Some(MissingData::InTree(Box::new(data))),
    };
    let shown_root = request.root().display();
    let holding = scans
        .iter()
        .filter(|scan| scan.holds[index] && scan.language.is_code());
    let nothing = || Candidates {
        path: request.root().to_string_lossy().into_owned(),
        candidates: Vec::new(),
        total_candidates: 0,
        skipped: 0,
        remaining: 0,
        similar: Vec::new(),
        files_with_name: holding.clone().count(),
        has_ignored_files: false,
    };
    let Some(first) = primary.first() else {
        let mut message = format!("no symbol '{name}' in '{shown_root}'");
        if files.is_empty() {
            message += ", which has no source files that ard can parse";
        }
        let mut data = nothing();
        let broken = holding.filter(|scan| !scan.unparsed.is_empty()).count();
        if data.files_with_name > 0 {
            let files = plural(data.files_with_name, "source file");
            message += &format!(", but the word is in {files}");
            if broken > 0 {
                message += &format!(", {broken} of them with syntax that could not be parsed");
            }
        }
        data.similar = similar(name, files, config);
        data.has_ignored_files = data.files_with_name == 0 && ignores_files(request, files.len());
        return Err(missing(ErrorCode::NotFound, message, data));
    };
    if !primary.iter().all(|other| lines(other) == lines(first)) {
        let total = primary.len();
        let count = plural(total, "symbol");
        if request.skip >= total {
            let message = format!(
                "cannot skip {}: '{name}' is the name of {count}",
                request.skip
            );
            return Err(missing(ErrorCode::Usage, message, nothing()));
        }
        let shown = primary.iter().skip(request.skip);
        let shown = shown.take(config.max_matches.get());
        let mut budget = Budget::new(config);
        let candidates = shown.map(|(scan, symbol)| {
            let is_like = |(other, like): &&(&Scan, &Symbol)| {
                other.path == scan.path && like.name == symbol.name
            };
            Candidate {
                is_overload: primary.iter().filter(is_like).nth(1).is_some(),
                ..Candidate::of(&scan.path, symbol, config)
            }
        });
        let candidates: Vec<Candidate> = candidates
            .take_while(|one| budget.admit(0, &one.line()).is_some())
            .collect();
        let end = request.skip + candidates.len();
        let message = format!("'{name}' is the name of {count} in '{shown_root}'");
        let data = Candidates {
            candidates,
            total_candidates: total,
            skipped: request.skip,
            remaining: total - end,
            ..nothing()
        };
        return Err(missing(ErrorCode::Ambiguous, message, data));
    }
    let (scan, symbol) = first;
    let is_same_file = |other: &Scan| other.path == scan.path;
    let declarations = others.iter().filter(|(other, declared)| {
        is_same_file(other) && declared.is_declaration && declared.name == symbol.name
    });
    let is_elsewhere =
        |(other, _): &&(&Scan, &Symbol)| scan.language.is_secondary() || !is_same_file(other);
    let elsewhere = others.iter().filter(is_elsewhere).chain(&in_secondary);
    Ok(Pick {
        path: scan.path.clone(),
        language: scan.language,
        unparsed: scan.unparsed.clone(),
        symbol: Position::of(symbol),
        part: None,
        declarations: declarations
            .map(|(_, declared)| Lines {
                start: declared.start,
                end: declared.end,
            })
            .collect(),
        elsewhere: elsewhere
            .map(|(other, symbol)| Elsewhere {
                path: other.path.to_string_lossy().into_owned(),
                symbol: Position::of(symbol),
            })
            .collect(),
    })
}

fn search_args(name: &str, request: &Request) -> Vec<OsString> {
    let last = name.rsplit([':', '.', '#']).next().unwrap_or(name);
    let mut args: Vec<OsString> = vec!["ard".into(), "search".into(), last.into()];
    args.extend(request.path.as_deref().map(operand));
    if !last.chars().all(words::is_word_char) {
        args.push("-F".into());
    }
    args.extend(request.filter.options().map(OsString::from));
    args
}

fn similar(name: &str, files: &[PathBuf], config: &Config) -> Vec<Candidate> {
    let last = name.rsplit([':', '.', '#']).next().unwrap_or(name);
    let wanted = Wanted::new(last);
    let files: Vec<&PathBuf> = files.iter().filter(|path| is_code(path)).collect();
    let found = in_parallel(&files, |path| {
        let bytes = read(path).unwrap_or_default();
        let decoded = match std::str::from_utf8(&bytes) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => {
                Cow::Owned(encoding::decode_bytes(&bytes).map_or(String::new(), |(text, ..)| text))
            }
        };
        let words = words::similar(&wanted, &decoded).into_iter();
        words
            .map(|(word, rank)| (word.to_owned(), rank))
            .collect::<Vec<_>>()
    });
    let mut by_word: HashMap<String, (usize, Vec<usize>)> = HashMap::new();
    for (file, words) in found.into_iter().enumerate() {
        for (word, rank) in words {
            let entry = by_word.entry(word).or_insert((rank, Vec::new()));
            entry.1.push(file);
        }
    }
    let mut ranked: Vec<(usize, String, Vec<usize>)> = by_word
        .into_iter()
        .map(|(word, (rank, files))| (rank, word, files))
        .collect();
    ranked.sort();
    ranked.truncate(MAX_SIMILAR_WORDS);
    let mut to_parse: Vec<usize> = Vec::new();
    for (.., files) in &ranked {
        for file in files {
            if to_parse.len() < MAX_SIMILAR_FILES && !to_parse.contains(file) {
                to_parse.push(*file);
            }
        }
    }
    let rank_of = |symbol: &Symbol| {
        let last = symbol.name.rsplit("::").next();
        ranked
            .iter()
            .position(|(_, word, _)| Some(word.as_str()) == last)
    };
    let symbols = in_parallel(&to_parse, |file| {
        let path = files[*file];
        let text = read(path).and_then(|bytes| Some(encoding::decode_bytes(&bytes)?.0))?;
        let parsed = syntax::parse_text(path, &text).ok()?;
        let named = parsed.symbols.iter();
        let named = named.filter(|symbol| symbol.kind != Kind::Block);
        let named = named.filter_map(|symbol| {
            Some((rank_of(symbol)?, *file, Candidate::of(path, symbol, config)))
        });
        Some(named.collect::<Vec<_>>())
    });
    let mut symbols: Vec<(usize, usize, Candidate)> =
        symbols.into_iter().flatten().flatten().collect();
    symbols.sort_by_key(|(rank, file, candidate)| (*rank, *file, candidate.start));
    symbols.dedup_by(|a, b| a.2.name == b.2.name);
    let similar = symbols.into_iter().take(MAX_SUGGESTIONS);
    similar.map(|(.., candidate)| candidate).collect()
}

impl Candidate {
    fn line(&self) -> String {
        let line = format!("{}\t{} {}", self.place(), self.kind.name(), self.name);
        if !self.is_overload {
            return line;
        }
        let signature = crate::budget::ClippedLine {
            text: &self.signature,
            truncated_chars: self.truncated_chars,
        };
        format!("{line} | {signature}").trim_end().to_owned()
    }
}

impl Missing {
    fn next(&self, request: &Request, limits: &Overrides) -> Option<Vec<OsString>> {
        match &self.data {
            Some(MissingData::InTree(data)) if data.remaining > 0 => {
                let skip = data.skipped + data.candidates.len();
                Some(request.next_args(&self.name, skip, limits))
            }
            _ => None,
        }
    }

    pub fn to_text(&self, request: &Request, limits: &Overrides) -> String {
        let mut out = format!("error: {}\n", self.error);
        let data = match &self.data {
            None => return out,
            Some(MissingData::InFile(choices)) => {
                return out + &choices.to_text(&self.name);
            }
            Some(MissingData::InTree(data)) => data,
        };
        for candidate in &data.candidates {
            out += &candidate.line();
            out.push('\n');
        }
        let mut hint = |label: &str, args: &[OsString]| {
            if let Some(command) = command_line(args) {
                let _ = writeln!(out, "{label}: {command}");
            }
        };
        if let Some(next) = self.next(request, limits) {
            hint("next", &next);
        }
        if let Some(first) = data.candidates.first() {
            let args = symbol_args(&first.file, &self.name, first.start);
            hint("select one", &args);
        }
        if data.total_candidates == 0 && data.files_with_name > 0 {
            hint("where it is used", &search_args(&self.name, request));
        }
        if data.has_ignored_files {
            let all = Filter {
                no_ignore: true,
                ..request.filter
            };
            let label = "ignore rules left out some files; to look there, too";
            hint(label, &request.args(&self.name, all));
        }
        if !data.similar.is_empty() {
            let similar = data.similar.iter();
            let similar: Vec<String> = similar
                .map(|one| format!("{} ({})", one.name, header_path(&one.place())))
                .collect();
            let _ = writeln!(out, "similar: {}", similar.join(", "));
        }
        out
    }
}

impl Answers {
    pub fn missing(&self) -> impl Iterator<Item = &Missing> {
        self.answers.iter().filter_map(|(_, answer)| match answer {
            Answer::Missing(missing) => Some(&**missing),
            _ => None,
        })
    }

    pub fn to_text(&self, limits: &Overrides) -> String {
        if let [(_, Answer::Found(extract))] = &self.answers[..] {
            return extract.to_text(extract.path(), limits);
        }
        let mut out = String::new();
        for (_, answer) in &self.answers {
            if let Answer::Found(extract) = answer {
                extract.push_section(&mut out, limits);
            }
        }
        places::push_next(&mut out, &self.rest, limits);
        out
    }

    pub fn to_json(self, request: &Request, limits: &Overrides) -> String {
        let has_missing = self.missing().next().is_some();
        let next = if self.rest.is_empty() {
            let mut extracts = self.answers.iter().filter_map(|(_, answer)| match answer {
                Answer::Found(extract) => Some(extract),
                _ => None,
            });
            extracts.find_map(|extract| extract.first_cut(limits))
        } else {
            Some(places::args(&self.rest, limits))
        };
        let mut answers = self.answers;
        if self.is_single {
            return match answers.remove(0).1 {
                Answer::Found(extract) => {
                    let path = extract.path().to_path_buf();
                    extract.to_envelope(&path, limits).to_json()
                }
                Answer::Missing(missing) => missing.into_json(request, limits),
                Answer::NotReached(_) => unreachable!("the first line is always shown"),
            };
        }
        let answers = answers.into_iter().map(|(name, answer)| match answer {
            Answer::Found(extract) => AnswerData::Found(Box::new((*extract).into())),
            Answer::NotReached(pick) => AnswerData::NotReached {
                path: pick.path.to_string_lossy().into_owned(),
                symbol: pick.symbol,
                skipped: true,
            },
            Answer::Missing(missing) => AnswerData::Missing {
                name,
                error: missing.error,
                data: missing.data,
            },
        });
        let data = AnswersData {
            symbols: answers.collect(),
        };
        let envelope = if has_missing {
            Envelope::partly_failed("symbol", data)
        } else {
            Envelope::success("symbol", data)
        };
        match next {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
        .to_json()
    }
}

impl Missing {
    fn into_json(self, request: &Request, limits: &Overrides) -> String {
        let next = self.next(request, limits);
        let Some(data) = self.data else {
            return Envelope::failure(Some("symbol"), self.error).to_json();
        };
        let envelope = Envelope::failure_with("symbol", self.error, data);
        match next {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
        .to_json()
    }
}

#[derive(Debug, Serialize)]
pub struct AnswersData {
    symbols: Vec<AnswerData>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum AnswerData {
    Found(Box<SymbolData>),
    NotReached {
        path: String,
        symbol: Position,
        skipped: bool,
    },
    Missing {
        name: String,
        error: Error,
        #[serde(flatten)]
        data: Option<MissingData>,
    },
}
