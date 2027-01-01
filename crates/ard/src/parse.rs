use std::path::{Path, PathBuf};

use ignore::DirEntry;
use regex::Regex;
use serde::Serialize;
use tree_sitter::{Node, Tree};

use crate::blocks::last_row;
use crate::content::Content;
use crate::encoding;
use crate::files::{self, Filter, in_parallel, shown_path};
use crate::language::Language;
use crate::model::{Envelope, Error, ErrorCode};
use crate::reader::{binary, cannot_read};
use crate::search::Globs;
use crate::syntax::{self, Kind, Structure, Symbol};

pub const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct Request {
    pub paths: Vec<PathBuf>,
    pub globs: Globs,
    pub with: Option<Regex>,
    pub filter: Filter,
}

#[derive(Debug, Serialize)]
pub struct ParseData {
    pub files: Vec<File>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct File {
    pub path: String,
    pub language: Option<&'static str>,
    pub test: bool,
    pub text: String,
    pub no_code: Vec<Bytes>,
    pub symbols: Vec<Found>,
}

#[derive(Debug, Serialize)]
pub struct Found {
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub line: usize,
    pub end: usize,
    pub code: Bytes,
    pub signature: String,
    pub parent: Option<usize>,
    pub test: bool,
}

type Bytes = (usize, usize);

struct Candidate {
    path: PathBuf,
    below: PathBuf,
    is_given: bool,
}

pub fn parse(request: &Request) -> Result<ParseData, Error> {
    let mut candidates = Vec::new();
    for path in &request.paths {
        let here = std::env::current_dir().unwrap_or_default();
        let data = path.metadata().map_err(|error| cannot_read(path, &error))?;
        if data.is_dir() {
            candidates.extend(below(path, &here, request));
        } else {
            candidates.push(Candidate {
                path: path.clone(),
                below: shown_in(path, &here),
                is_given: true,
            });
        }
    }
    let size = |one: &Candidate| one.path.metadata().map_or(0, |data| data.len());
    let read = in_parallel(&candidates, |one| {
        if size(one) > MAX_BYTES {
            return Err(too_much(size(one)));
        }
        file(one, request.with.as_ref())
    });
    let mut data = ParseData {
        files: Vec::new(),
        skipped: Vec::new(),
    };
    let mut total = 0;
    for (one, read) in candidates.iter().zip(read) {
        match read {
            Ok(Some(file)) => {
                total += file.text.len() as u64;
                data.files.push(file);
            }
            Ok(None) => {}
            Err(error) if one.is_given => return Err(error),
            Err(_) => data
                .skipped
                .push(shown_path(&one.path).display().to_string()),
        }
    }
    if total > MAX_BYTES {
        return Err(too_much(total));
    }
    Ok(data)
}

fn too_much(bytes: u64) -> Error {
    let megabytes = |bytes: u64| bytes.div_ceil(1024 * 1024);
    let message = format!(
        "these files have {} MB, and {} MB is the limit for one call\n\
         take fewer: name a directory, -g '*.rs' for some names, or -e PATTERN for the files with a match",
        megabytes(bytes),
        megabytes(MAX_BYTES)
    );
    Error::new(ErrorCode::Usage, message)
}

fn shown_in(path: &Path, here: &Path) -> PathBuf {
    let inside = path.strip_prefix(here);
    let last = path.file_name().map_or(path, Path::new);
    match path.is_absolute() {
        true => inside.unwrap_or(last).into(),
        false => path.into(),
    }
}

fn below(root: &Path, here: &Path, request: &Request) -> Vec<Candidate> {
    let admits = request.globs.filter(root);
    let is_wanted = move |entry: &DirEntry| {
        let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
        entry.depth() == 0 || admits(entry.path(), is_dir)
    };
    let mut walk = files::walk(root, request.filter);
    walk.sort_by_file_name(Ord::cmp);
    let entries = walk.build().flatten().filter(is_wanted);
    let files = entries.filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()));
    let candidate = |entry: DirEntry| Candidate {
        below: shown_in(root, here).join(entry.path().strip_prefix(root).unwrap_or(entry.path())),
        path: shown_path(entry.path()).into(),
        is_given: false,
    };
    files.map(candidate).collect()
}

fn file(one: &Candidate, with: Option<&Regex>) -> Result<Option<File>, Error> {
    let path = &one.path;
    let (text, language, tree, symbols) = match syntax::parse(path) {
        Ok(outline) => (
            outline.text,
            Some(outline.language),
            Some(outline.tree),
            outline.symbols,
        ),
        Err(error) if error.code == ErrorCode::UnsupportedLanguage => {
            (plain(path)?, None, None, Vec::new())
        }
        Err(error) => return Err(error),
    };
    if with.is_some_and(|with| !with.is_match(&text)) {
        return Ok(None);
    }
    let is_test = is_test_file(&one.below);
    let tree = match &tree {
        Some(Structure::Code(tree)) => Some(tree),
        _ => None,
    };
    let mut no_code = tree.map_or(Vec::new(), no_code);
    let mut symbols = found(&text, symbols, is_test, language, tree);
    let codes = symbols.iter().map(|symbol| symbol.code);
    let offsets = codes.chain(no_code.iter().copied());
    let units = Units::new(&text, offsets.flat_map(|(a, b)| [a, b]).collect());
    for range in &mut no_code {
        *range = units.of(*range);
    }
    for symbol in &mut symbols {
        symbol.code = units.of(symbol.code);
    }
    Ok(Some(File {
        path: shown_path(path).display().to_string(),
        language: language.map(Language::name),
        test: is_test,
        no_code,
        symbols,
        text: with_plain_breaks(text),
    }))
}

fn plain(path: &Path) -> Result<String, Error> {
    let failed = |error| cannot_read(path, &error);
    let mut file = Content::open(path)?;
    let Some(encoding) = encoding::sniff(&mut file).map_err(failed)? else {
        return Err(binary(path));
    };
    let (text, ..) = syntax::decode(&mut file, encoding).map_err(failed)?;
    Ok(text)
}

fn with_plain_breaks(text: String) -> String {
    match text.contains("\r\n") {
        true => text.replace("\r\n", "\n"),
        false => text,
    }
}

struct Units {
    offsets: Vec<usize>,
    units: Vec<usize>,
}

impl Units {
    fn new(text: &str, mut offsets: Vec<usize>) -> Self {
        offsets.sort_unstable();
        offsets.dedup();
        let (mut at, mut units) = (0, 0);
        let count = |offset: &usize| {
            let part = &text[at..*offset];
            units += part.encode_utf16().count() - part.matches("\r\n").count();
            at = *offset;
            units
        };
        Self {
            units: offsets.iter().map(count).collect(),
            offsets,
        }
    }

    fn of(&self, (start, end): Bytes) -> Bytes {
        let unit = |offset| self.units[self.offsets.partition_point(|other| *other < offset)];
        (unit(start), unit(end))
    }
}

fn no_code(tree: &Tree) -> Vec<Bytes> {
    let mut ranges: Vec<Bytes> = Vec::new();
    let mut open = vec![tree.root_node()];
    while let Some(node) = open.pop() {
        let mut inner = Vec::new();
        if node.is_named() && is_no_code(node.kind()) {
            filled_in(node, &mut inner);
            let mut at = node.start_byte();
            for part in &inner {
                ranges.push((at, part.start_byte()));
                at = part.end_byte();
            }
            ranges.push((at, node.end_byte()));
        } else {
            let mut cursor = node.walk();
            inner.extend(node.children(&mut cursor));
        }
        open.extend(inner.into_iter().rev());
    }
    ranges.sort_unstable();
    let mut joined: Vec<Bytes> = Vec::with_capacity(ranges.len());
    for range in ranges.into_iter().filter(|(start, end)| start < end) {
        match joined.last_mut() {
            Some(last) if range.0 <= last.1 => last.1 = last.1.max(range.1),
            _ => joined.push(range),
        }
    }
    joined
}

fn filled_in<'t>(node: Node<'t>, found: &mut Vec<Node<'t>>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.is_named() && is_filled_in(child.kind()) {
            true => found.push(child),
            false => filled_in(child, found),
        }
    }
}

fn code_of(symbol: &Symbol, text: &str, starts: &[usize], tree: Option<&Tree>) -> Bytes {
    let signature = &symbol.signature_range;
    let last = starts.get(symbol.end).map_or(text.len(), |next| next - 1);
    let whole = |tree: &Tree| {
        let inside = signature.start..signature.end.max(signature.start + 1);
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(inside.start, inside.end - 1)?;
        loop {
            let holds = node.start_byte() <= inside.start && inside.end <= node.end_byte();
            if holds && last_row(node, text) + 1 >= symbol.end {
                return Some(node.end_byte());
            }
            node = node.parent()?;
        }
    };
    let end = tree.and_then(whole).unwrap_or(last);
    (
        signature.start,
        end.clamp(signature.start, last.max(signature.start)),
    )
}

fn is_no_code(kind: &str) -> bool {
    kind.contains("comment")
        || kind.ends_with("string_literal")
        || kind.ends_with("string") && kind != "concatenated_string"
        || matches!(
            kind,
            "char_literal"
                | "character"
                | "character_literal"
                | "heredoc_body"
                | "heredoc_content"
                | "interpolated_string_expression"
                | "regex"
                | "regex_literal"
                | "rune_literal"
        )
}

fn is_filled_in(kind: &str) -> bool {
    let is_part = ["interpol", "substitution", "expansion"]
        .iter()
        .any(|part| kind.contains(part));
    is_part
        && !["text", "content", "start", "end", "string_expression"]
            .iter()
            .any(|end| kind.ends_with(end))
}

fn found(
    text: &str,
    symbols: Vec<Symbol>,
    is_test: bool,
    language: Option<Language>,
    tree: Option<&Tree>,
) -> Vec<Found> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |at: usize| starts.partition_point(|start| *start <= at);
    let mut found: Vec<Found> = Vec::new();
    let mut around: Vec<usize> = Vec::new();
    let named = symbols.into_iter().filter(|one| one.kind != Kind::Block);
    for symbol in named {
        let code = code_of(&symbol, text, &starts, tree);
        while around
            .last()
            .is_some_and(|outer| found[*outer].code.1 < code.1 || found[*outer].end < symbol.end)
        {
            around.pop();
        }
        let parent = around.last().copied();
        let line = line_of(symbol.signature_range.start).clamp(symbol.start, symbol.end);
        let above = &text
            [starts[symbol.start - 1]..symbol.signature_range.start.max(starts[symbol.start - 1])];
        let is_marked = language == Some(Language::Rust)
            && (above.contains("cfg(test)") || above.contains("#[test]"));
        let is_module =
            symbol.kind == Kind::Module && matches!(symbol.name.as_str(), "test" | "tests");
        let is_test =
            is_test || is_marked || is_module || parent.is_some_and(|parent| found[parent].test);
        around.push(found.len());
        found.push(Found {
            kind: symbol.kind,
            name: symbol.name,
            start: symbol.start,
            line,
            end: symbol.end,
            code,
            signature: symbol.signature,
            parent,
            test: is_test,
        });
    }
    found
}

fn is_test_file(path: &Path) -> bool {
    let is_test_folder = |name: &str| {
        matches!(
            name,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "androidTest" | "testing"
        ) || name.ends_with("Tests")
    };
    let mut parts = path.iter().map(|part| part.to_string_lossy());
    let Some(name) = parts.next_back() else {
        return false;
    };
    let stem = name.rsplit_once('.').map_or(&*name, |(stem, _)| stem);
    let ends = [
        "_test", "_tests", "_spec", ".test", ".spec", "Test", "Tests", "Spec",
    ];
    parts.any(|part| is_test_folder(&part))
        || matches!(stem, "test" | "tests" | "conftest")
        || stem.starts_with("test_")
        || ends.iter().any(|end| stem.ends_with(end))
}

impl ParseData {
    pub fn to_json(self) -> String {
        Envelope::success("parse", self).to_json()
    }
}
