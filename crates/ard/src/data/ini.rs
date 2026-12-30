use std::ops::Range;

use super::flow::line_end;
use super::{Builder, Shape, Tree};

struct Scanner {
    builder: Builder,
    end: usize,
}

pub(super) fn parse(text: &str) -> Tree {
    let mut scanner = Scanner {
        builder: Builder::default(),
        end: 0,
    };
    let mut at = if text.starts_with('\u{FEFF}') { 3 } else { 0 };
    let mut is_continued = false;
    let mut column = 0;
    while at < text.len() {
        let end = line_end(text.as_bytes(), at);
        let line = text[at..end].trim_end();
        let content = line.trim_start();
        let indent = line.len() - content.len();
        let start = at + indent;
        at = end + 1;
        let ends_open = content.ends_with('\\') && !content.ends_with("\\\\");
        if is_continued {
            scanner.end = start + content.len();
            is_continued = ends_open;
            continue;
        }
        if content.is_empty() || content.starts_with(['#', ';', '!']) {
            continue;
        }
        if let Some(name) = section(content) {
            scanner.builder.close_to(0, scanner.end);
            let name = start + name.start..start + name.end;
            scanner.end = start + content.len();
            let body = scanner.end;
            scanner.builder.open(name, start, body, Shape::Map);
            column = usize::MAX;
            continue;
        }
        if indent > column && scanner.has_key() {
            scanner.end = start + content.len();
            continue;
        }
        column = indent;
        scanner.close_key();
        let (key, value) = entry(content);
        scanner.end = start + content.len();
        if let Some(quote) = open_quote(&content[value..]) {
            let value_start = start + value + 1;
            if let Some(length) = closing(&text[value_start..], quote) {
                scanner.end = value_start + length + 1;
                at = line_end(text.as_bytes(), scanner.end) + 1;
            }
        }
        is_continued = ends_open;
        let key = start + key.start..start + key.end;
        scanner
            .builder
            .open(key, start, start + value, Shape::Value);
    }
    let end = scanner.end;
    scanner.builder.finish(end)
}

fn section(content: &str) -> Option<Range<usize>> {
    let rest = content.strip_prefix('[')?;
    let length = rest.find(']')?;
    let after = rest[length + 1..].trim_start_matches(']').trim_start();
    let is_section = after.is_empty() || after.starts_with(['#', ';']);
    let is_named = !rest[..length].trim().is_empty();
    (is_section && is_named).then_some(1..length + 1)
}

fn entry(content: &str) -> (Range<usize>, usize) {
    let start = match content.strip_prefix("export ") {
        Some(rest) => content.len() - rest.trim_start().len(),
        None => 0,
    };
    let rest = &content[start..];
    let marks = rest
        .char_indices()
        .filter(|(at, c)| matches!(c, '=' | ':') && !rest[..*at].ends_with('\\'));
    let equals = rest.find('=');
    let mark = marks.map(|(at, _)| at).next();
    let mark = match (mark, equals) {
        (Some(mark), Some(equals)) if rest[mark..].starts_with(':') => {
            let is_apart = rest[mark + 1..].starts_with(' ');
            Some(if is_apart { mark } else { equals })
        }
        (mark, _) => mark,
    };
    let Some(mark) = mark else {
        let length = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let value = rest.len() - rest[length..].trim_start().len();
        return (start..start + length, start + value);
    };
    let value = &rest[mark + 1..];
    let value = content.len() - value.trim_start().len();
    (start..start + rest[..mark].trim_end().len(), value)
}

fn open_quote(value: &str) -> Option<char> {
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    closing(&value[1..], quote).is_none().then_some(quote)
}

fn closing(text: &str, quote: char) -> Option<usize> {
    let mut is_escaped = false;
    text.char_indices()
        .find(|(_, c)| {
            let is_end = *c == quote && !is_escaped;
            is_escaped = *c == '\\' && !is_escaped;
            is_end
        })
        .map(|(at, _)| at)
}

impl Scanner {
    fn has_key(&self) -> bool {
        let innermost = self.builder.open.last();
        innermost.is_some_and(|index| self.builder.tree.nodes[*index].shape == Shape::Value)
    }

    fn close_key(&mut self) {
        if self.has_key() {
            let end = self.end;
            self.builder.close(end);
        }
    }
}
