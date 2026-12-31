use std::collections::HashSet;
use std::ops::Range;

use crate::errors::Unparsed;
use crate::source::Source;
use crate::syntax::{Kind, Symbol};

const MAX_TARGETS: usize = 20;
const CONDITIONS: [&str; 6] = ["else", "endif", "ifdef", "ifeq", "ifndef", "ifneq"];
const PREFIXES: [&str; 4] = ["export", "override", "private", "unexport"];

enum What<'a> {
    Variable(&'a str),
    Targets(Vec<&'a str>, &'a str),
    Other,
}

struct Rule {
    first: usize,
    count: usize,
}

pub fn symbols(text: &str) -> (Vec<Symbol>, Unparsed) {
    let source = Source::new(text);
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut known = HashSet::new();
    let mut rule: Option<Rule> = None;
    let mut unclosed = None;
    let mut define: Option<(usize, usize)> = None;
    let mut at = 0;
    while at < text.len() {
        let start = at;
        let (line, end) = logical_line(text, at);
        at = end;
        let content = line.trim();
        let last = source.last_line(&(start..start + line.trim_end().len()));
        let first_word = content.split_whitespace().next().unwrap_or_default();
        if let Some((_, depth)) = &mut define {
            if first_word == "define" {
                *depth += 1;
            } else if first_word == "endef" {
                *depth -= 1;
            }
            if *depth == 0 {
                if let Some(index) = define.take().map(|(index, _)| index) {
                    symbols[index].end = last;
                }
                unclosed = None;
            }
            continue;
        }
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        if line.starts_with('\t')
            && let Some(rule) = &rule
        {
            for symbol in &mut symbols[rule.first..rule.first + rule.count] {
                symbol.end = last;
            }
            continue;
        }
        if CONDITIONS.contains(&first_word) {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let range = start + indent..start + line.trim_end().len();
        let mut add = |kind, name: &str, signature: String| {
            symbols.push(symbol(&source, kind, name, &range, signature));
        };
        if let Some(name) = defined(content) {
            add(Kind::Macro, name, String::new());
            define = Some((symbols.len() - 1, 1));
            unclosed = Some(range.start);
            rule = None;
            continue;
        }
        match what(content) {
            What::Variable(name) => {
                if !name.contains(['$', ' ']) && known.insert(name.to_owned()) {
                    add(Kind::Variable, name, name.to_owned());
                }
                rule = None;
            }
            What::Targets(names, needed) => {
                let shown: Vec<&str> = needed.split_whitespace().collect();
                let shown = shown.join(" ");
                let shown = shown.replace(" \\ ", " ");
                let names = names.into_iter().take(MAX_TARGETS);
                let names = names.filter(|name| !is_special(name));
                let mut count = 0;
                for name in names {
                    add(Kind::Target, name, shown.clone());
                    count += 1;
                }
                rule = Some(Rule {
                    first: symbols.len() - count,
                    count,
                });
            }
            What::Other => rule = None,
        }
    }
    let line = unclosed.map(|at| source.line_of(at));
    let line = line.map(|start| crate::errors::Lines { start, end: start });
    (symbols, Unparsed::among(line.into_iter().collect()))
}

fn symbol(
    source: &Source,
    kind: Kind,
    name: &str,
    range: &Range<usize>,
    signature: String,
) -> Symbol {
    Symbol {
        kind,
        name: name.to_owned(),
        start: source.above(range.start, &["#"]),
        end: source.last_line(range),
        depth: 0,
        signature,
        signature_range: range.clone(),
        is_declaration: false,
    }
}

fn is_special(name: &str) -> bool {
    let rest = name.strip_prefix('.').unwrap_or_default();
    !rest.is_empty()
        && rest
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
}

fn logical_line(text: &str, start: usize) -> (&str, usize) {
    let mut at = start;
    loop {
        let length = text[at..].find('\n').map(|length| length + 1);
        at = length.map_or(text.len(), |length| at + length);
        let line = &text[start..at];
        let content = line.strip_suffix('\n').unwrap_or(line);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let is_open = content.ends_with('\\');
        if !is_open || at >= text.len() {
            return (line, at);
        }
    }
}

fn defined(content: &str) -> Option<&str> {
    let mut words = content.split_whitespace();
    let word = words.find(|word| !PREFIXES.contains(word))?;
    let name = words.next().filter(|_| word == "define")?;
    Some(name.trim_end_matches(['=', ':', '?', '+']))
}

fn what(content: &str) -> What<'_> {
    let mut depth = 0_usize;
    let bytes = content.as_bytes();
    let mut colon = None;
    for (at, byte) in bytes.iter().enumerate() {
        let next = bytes.get(at + 1).copied().unwrap_or_default();
        match byte {
            b'(' | b'{' => depth += 1,
            b')' | b'}' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            b'#' => break,
            b'=' => {
                let before = content[..at].trim_end_matches(['?', '+', ':', '!']);
                let words = before.split_whitespace();
                let names: Vec<&str> = words.filter(|word| !PREFIXES.contains(word)).collect();
                return match (colon, &names[..]) {
                    (None, [name]) => What::Variable(name),
                    _ => What::Other,
                };
            }
            b':' if colon.is_some() => {}
            b':' if next == b'=' || bytes[at..].starts_with(b"::=") => {}
            b':' if bytes[at..].starts_with(b":::=") => {}
            b':' if next == b'\\' || next == b'/' && at == 1 => {}
            b':' => colon = Some(at),
            b';' if colon.is_some() => break,
            _ => {}
        }
    }
    let Some(colon) = colon else {
        return What::Other;
    };
    let names = content[..colon].trim_end_matches('&').split_whitespace();
    let needed = content[colon + 1..].trim_start_matches(':');
    What::Targets(names.filter(|name| *name != "\\").collect(), needed)
}
