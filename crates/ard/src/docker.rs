use std::ops::Range;

use crate::budget::elide_middle;
use crate::errors::{Lines, Unparsed};
use crate::reader::{on_one_line, plural};
use crate::source::Source;
use crate::syntax::{Kind, Symbol};

const MAX_TEXT: usize = 100;
const MIN_LINES: usize = 5;
const LAST_WORDS: [&str; 3] = ["CMD", "ENTRYPOINT", "EXPOSE"];

struct Instruction {
    word: String,
    range: Range<usize>,
    rest: String,
}

pub fn symbols(text: &str) -> (Vec<Symbol>, Unparsed) {
    let source = Source::new(text);
    let (instructions, errors) = instructions(text);
    let symbol = |kind, name: String, range: Range<usize>, depth, signature: String| Symbol {
        kind,
        name,
        start: source.above(range.start, &["#"]),
        end: source.last_line(&range),
        depth,
        signature,
        signature_range: range.start..range.start,
        is_declaration: false,
    };
    let mut symbols = Vec::new();
    let is_from = |one: &Instruction| one.word == "FROM";
    let first = instructions.iter().position(is_from);
    let (before, mut rest) = instructions.split_at(first.unwrap_or(instructions.len()));
    for one in before.iter().filter(|one| one.word == "ARG") {
        for name in one.rest.split_whitespace() {
            let name = name.split('=').next().unwrap_or_default().to_owned();
            symbols.push(symbol(
                Kind::Variable,
                name.clone(),
                one.range.clone(),
                0,
                name,
            ));
        }
    }
    let mut count = 0;
    while let Some((from, others)) = rest.split_first() {
        let length = others.iter().position(is_from).unwrap_or(others.len());
        let (steps, after) = others.split_at(length);
        rest = after;
        let (image, name) = stage(&from.rest);
        let name = name.unwrap_or_else(|| count.to_string());
        count += 1;
        let end = steps.last().unwrap_or(from).range.end;
        let steps_done = match steps.len() {
            0 => String::new(),
            count => format!(" | {}", plural(count, "step")),
        };
        let signature = format!("from {image}{steps_done}");
        let range = from.range.start..end;
        symbols.push(symbol(Kind::Stage, name, range, 0, signature));
        for one in steps {
            let lines = source.last_line(&one.range) - source.line_of(one.range.start) + 1;
            let is_hidden = matches!(one.word.as_str(), "ARG" | "ENV");
            let is_listed = LAST_WORDS.contains(&one.word.as_str());
            if is_listed || (lines >= MIN_LINES && !is_hidden) {
                let shown = format!("{} {}", one.word, one.rest);
                let shown = elide_middle(&shown, MAX_TEXT).into_owned();
                symbols.push(symbol(
                    Kind::Step,
                    String::new(),
                    one.range.clone(),
                    1,
                    shown,
                ));
            }
        }
    }
    let line = |at: &usize| {
        let start = source.line_of(*at);
        Lines { start, end: start }
    };
    (symbols, Unparsed::among(errors.iter().map(line).collect()))
}

fn stage(rest: &str) -> (String, Option<String>) {
    let words = rest.split_whitespace();
    let words: Vec<&str> = words.skip_while(|word| word.starts_with("--")).collect();
    let is_named = words.len() > 2 && words[1].eq_ignore_ascii_case("as");
    let image = words.first().copied().unwrap_or_default();
    let image = image.split("@sha256:").next().unwrap_or_default();
    (image.to_owned(), is_named.then(|| words[2].to_owned()))
}

fn heredocs(line: &str) -> Vec<String> {
    let parts = line.split("<<").skip(1);
    let tags = parts.filter_map(|part| {
        let part = part.strip_prefix('-').unwrap_or(part);
        let quote = part.chars().next().filter(|c| matches!(c, '"' | '\''));
        let part = quote.map_or(part, |quote| part.trim_start_matches(quote));
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let length = part.find(|c| !is_name(c)).unwrap_or(part.len());
        let is_tag = part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        is_tag.then(|| part[..length].to_owned())
    });
    tags.collect()
}

fn instructions(text: &str) -> (Vec<Instruction>, Vec<usize>) {
    let mut found: Vec<Instruction> = Vec::new();
    let mut errors = Vec::new();
    let mut escape = '\\';
    let mut tags: Vec<String> = Vec::new();
    let mut is_continued = false;
    let mut at = 0;
    for whole in text.split_inclusive('\n') {
        let start = at;
        at += whole.len();
        let line = whole.trim_start_matches('\u{FEFF}').trim();
        let end = start + whole.trim_end().len();
        if let Some(tag) = tags.first() {
            if line == tag {
                tags.remove(0);
            }
            if let Some(last) = found.last_mut() {
                last.range.end = end.max(last.range.end);
            }
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            let setting = comment.trim().to_ascii_lowercase();
            if found.is_empty() && setting.replace(' ', "") == "escape=`" {
                escape = '`';
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let content = line.trim_end_matches(escape).trim_end();
        if is_continued && let Some(last) = found.last_mut() {
            last.range.end = end;
            if last.rest.len() < 4 * MAX_TEXT {
                last.rest += " ";
                last.rest += &on_one_line(content);
            }
        } else {
            let (word, rest) = content
                .split_once(char::is_whitespace)
                .unwrap_or((content, ""));
            if !word.bytes().all(|byte| byte.is_ascii_alphabetic()) {
                errors.push(start);
                is_continued = line.ends_with(escape);
                continue;
            }
            let indent = whole.len() - whole.trim_start_matches(['\u{FEFF}', ' ', '\t']).len();
            found.push(Instruction {
                word: word.to_ascii_uppercase(),
                range: start + indent..end,
                rest: on_one_line(rest.trim()),
            });
        }
        is_continued = line.ends_with(escape);
        let word = found.last().map_or("", |last| last.word.as_str());
        if matches!(word, "ADD" | "COPY" | "RUN") {
            tags = heredocs(line);
        }
    }
    (found, errors)
}
