mod lexer;
mod statement;

use std::collections::BTreeMap;
use std::ops::Range;

use crate::budget::elide_middle;
use crate::errors::{Lines, Unparsed};
use crate::reader::{on_one_line, plural};
use crate::syntax::{Kind, Symbol};

use statement::{Scanner, Statement, What};

const MAX_NAME: usize = 60;
const MAX_NAMES: usize = 160;
const MAX_TEXT: usize = 100;
const FIRST_WORDS: [&str; 3] = ["ALTER", "CREATE", "DROP"];

struct Source<'a> {
    text: &'a str,
    lines: Vec<usize>,
}

#[derive(Default)]
struct Run {
    lines: Option<Lines>,
    range: Range<usize>,
    counts: BTreeMap<(usize, String), usize>,
    kinds: Vec<String>,
    only: String,
}

pub fn symbols(text: &str) -> (Vec<Symbol>, Unparsed) {
    let source = Source::new(text);
    let mut scanner = Scanner::new(text);
    let mut symbols: Vec<Symbol> = Vec::new();
    let mut rows = 0;
    let mut run = Run::default();
    for statement in scanner.by_ref() {
        if source.is_trivial(&statement) {
            run.add(&source, &statement);
            continue;
        }
        symbols.extend(run.take());
        let symbol = source.symbol(&statement);
        if symbol.kind == Kind::Rows {
            let before = symbols.last_mut();
            let before = before.filter(|before| {
                before.kind == Kind::Rows && before.name.eq_ignore_ascii_case(&symbol.name)
            });
            let is_known = statement.rows > 0 && rows > 0;
            if let Some(before) = before.filter(|_| is_known) {
                rows += statement.rows;
                before.end = symbol.end;
                before.signature = plural(rows, "row");
                continue;
            }
            rows = statement.rows;
        }
        let mut inner = source.ctes(&statement, &symbol);
        inner.extend(source.members(&statement, &symbol));
        symbols.push(symbol);
        symbols.extend(inner);
    }
    symbols.extend(run.take());
    let line = |at: usize| {
        let start = source.line_of(at);
        Lines { start, end: start }
    };
    let errors = scanner.errors().into_iter().map(line);
    (symbols, Unparsed::among(errors.collect()))
}

impl Run {
    fn add(&mut self, source: &Source, statement: &Statement) {
        let lines = Lines {
            start: source.above(statement.range.start),
            end: source.last_line(&statement.range),
        };
        match &mut self.lines {
            Some(all) => all.end = lines.end,
            None => {
                self.lines = Some(lines);
                self.range = statement.range.start..statement.range.start;
                self.only = source.plain(&statement.range);
            }
        }
        let word = |index: usize| {
            let word = statement.words[index].clone()?;
            Some(source.text[word].to_uppercase())
        };
        let mut kind = word(0).unwrap_or_else(|| "template".to_owned());
        if FIRST_WORDS.contains(&kind.as_str())
            && let Some(second) = word(1)
        {
            kind = format!("{kind} {second}");
        }
        if kind == "END" && !self.kinds.is_empty() {
            return;
        }
        let known = self.kinds.iter().position(|known| *known == kind);
        let index = known.unwrap_or_else(|| {
            self.kinds.push(kind.clone());
            self.kinds.len() - 1
        });
        *self.counts.entry((index, kind)).or_default() += 1;
    }

    fn take(&mut self) -> Option<Symbol> {
        let run = std::mem::take(self);
        let lines = run.lines?;
        let ends = ["END", "EXCEPTION", "LANGUAGE"];
        if run.kinds.iter().all(|kind| ends.contains(&kind.as_str())) {
            return None;
        }
        let total: usize = run.counts.values().sum();
        let is_one = total == 1;
        let kinds = run.counts.iter().map(|((_, kind), count)| match count {
            1 => kind.clone(),
            count => format!("{count} {kind}"),
        });
        Some(Symbol {
            kind: if is_one {
                Kind::Statement
            } else {
                Kind::Statements
            },
            name: String::new(),
            start: lines.start,
            end: lines.end,
            depth: 0,
            signature: if is_one { run.only } else { list(kinds, total) },
            signature_range: run.range,
            is_declaration: false,
        })
    }
}

fn list(names: impl Iterator<Item = String>, total: usize) -> String {
    let mut line = String::new();
    for (index, name) in names.enumerate() {
        let between = if line.is_empty() { "" } else { ", " };
        if !line.is_empty() && line.chars().count() + name.chars().count() > MAX_NAMES {
            return format!("{line}, +{}", total - index);
        }
        line += between;
        line += &name;
    }
    line
}

impl<'a> Source<'a> {
    fn new(text: &'a str) -> Self {
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        Self {
            text,
            lines: std::iter::once(0).chain(breaks).collect(),
        }
    }

    fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|start| *start <= at)
    }

    fn last_line(&self, range: &Range<usize>) -> usize {
        self.line_of(range.end.max(range.start + 1) - 1)
    }

    fn line(&self, line: usize) -> &'a str {
        let end = self.lines.get(line).copied().unwrap_or(self.text.len());
        self.text[self.lines[line - 1]..end].trim()
    }

    fn above(&self, at: usize) -> usize {
        let own = self.line_of(at);
        let mut line = own;
        while line > 1 {
            let above = self.line(line - 1);
            if above.starts_with("--") {
                line -= 1;
            } else if above.ends_with("*/") && !above.contains("/*!") {
                let mut start = (1..line).rev().take(200);
                match start.find(|start| self.line(*start).starts_with("/*")) {
                    Some(start) => line = start,
                    None => return line,
                }
            } else {
                return line;
            }
        }
        line
    }

    fn named(&self, start: usize, own: usize) -> Option<String> {
        let mut above = (start..own).map(|line| self.line(line));
        above.find_map(|line| {
            let line = line.trim_start_matches(['-', '/', '*', ' ']);
            let name = line.strip_prefix("name:")?.split_whitespace().next()?;
            Some(name.to_owned())
        })
    }

    fn part(&self, range: &Range<usize>) -> String {
        let part = &self.text[range.clone()];
        if let Some(inside) = part.strip_prefix("{{") {
            let inside = inside.trim_end_matches("}}").trim_matches(['-', ' ']);
            return format!("{{{{ {} }}}}", on_one_line(inside));
        }
        for (open, close) in [('"', '"'), ('`', '`'), ('[', ']')] {
            let inside = part.strip_prefix(open);
            if let Some(inside) = inside.and_then(|inside| inside.strip_suffix(close)) {
                let doubled = format!("{close}{close}");
                return on_one_line(&inside.replace(&doubled, &close.to_string()));
            }
        }
        part.to_owned()
    }

    fn name(&self, parts: &[Range<usize>]) -> String {
        let parts: Vec<String> = parts.iter().map(|part| self.part(part)).collect();
        parts.join("::")
    }

    fn shown(&self, range: &Range<usize>) -> String {
        elide_middle(&self.part(range), MAX_NAME).into_owned()
    }

    fn plain(&self, range: &Range<usize>) -> String {
        let mut line = String::new();
        let mut is_text = false;
        for c in self.text[range.clone()].chars().take(MAX_TEXT * 4) {
            if c == '\'' {
                is_text = !is_text;
                line += if is_text { "'" } else { "…'" };
            } else if is_text || (c.is_whitespace() && line.ends_with(' ')) {
            } else {
                line.push(if c.is_whitespace() { ' ' } else { c });
            }
        }
        elide_middle(line.trim_end_matches([';', ' ']), MAX_TEXT).into_owned()
    }

    fn collapsed(&self, range: Range<usize>) -> String {
        let words = self.text[range].split_whitespace();
        let line = words.collect::<Vec<_>>().join(" ");
        line.trim_end_matches([';', ' ']).to_owned()
    }

    fn is_word(&self, word: Option<&Range<usize>>, wanted: &[&str]) -> bool {
        word.is_some_and(|word| {
            let word = &self.text[word.clone()];
            wanted
                .iter()
                .any(|wanted| word.eq_ignore_ascii_case(wanted))
        })
    }

    fn is_trivial(&self, statement: &Statement) -> bool {
        match statement.what {
            What::Other => true,
            What::Object(kind) => {
                statement.name.is_empty() && kind != Kind::Index
                    || !self.is_word(statement.words[0].as_ref(), &["CREATE"])
                        && !statement.has_select
            }
            What::Alter => {
                let action = self.collapsed(statement.after_name..statement.range.end);
                let action = action.to_uppercase();
                statement.name.is_empty()
                    || ["OWNER TO", "DISABLE", "ENABLE", "REPLICA"]
                        .iter()
                        .any(|start| action.starts_with(start))
            }
            What::Rows => statement.name.is_empty(),
            What::Query => {
                let is_change = ["UPDATE", "DELETE", "MERGE", "WITH"];
                statement.tables.is_empty()
                    && !self.is_word(statement.words[0].as_ref(), &is_change)
                    && self.last_line(&statement.range) - self.line_of(statement.range.start) < 3
            }
        }
    }

    fn tables(&self, statement: &Statement) -> String {
        if statement.tables.is_empty() {
            return String::new();
        }
        let tables = statement.tables.iter().map(|table| self.shown_path(table));
        format!("from {}", list(tables, statement.tables.len()))
    }

    fn shown_path(&self, range: &Range<usize>) -> String {
        let text = &self.text[range.clone()];
        if text.starts_with("{{") {
            return self.shown(range);
        }
        let plain: String = text
            .chars()
            .filter(|c| !matches!(c, '"' | '`' | '[' | ']') && !c.is_whitespace())
            .collect();
        elide_middle(&plain, MAX_NAME).into_owned()
    }

    fn signature(&self, statement: &Statement) -> (String, Range<usize>) {
        let header = statement.after_name..statement.header_end.max(statement.after_name);
        let own = || (self.collapsed(header.clone()), header.clone());
        match statement.what {
            What::Object(Kind::Table) if statement.column_count > 0 => {
                let count = statement.column_count;
                let names = statement.columns.iter().map(|column| self.shown(column));
                let columns = format!("{}: {}", plural(count, "column"), list(names, count));
                (columns, header.start..header.start)
            }
            What::Object(Kind::Table | Kind::View) => {
                let columns = self.collapsed(header.clone());
                let from = self.tables(statement);
                let between = if columns.is_empty() || from.is_empty() {
                    ""
                } else {
                    " "
                };
                (format!("{columns}{between}{from}"), header)
            }
            What::Rows => {
                let from = self.tables(statement);
                let rows = match statement.rows {
                    0 if from.is_empty() => String::new(),
                    0 => from,
                    rows => plural(rows, "row"),
                };
                (rows, header.start..header.start)
            }
            What::Query => {
                let is_with = self.is_word(statement.words[0].as_ref(), &["WITH", "FROM"]);
                let verb = statement.words[0].clone().filter(|_| !is_with);
                let verb = verb.map_or("SELECT".to_owned(), |verb| self.text[verb].to_uppercase());
                let from = self.tables(statement);
                (
                    format!("{verb} {from}").trim().to_owned(),
                    header.start..header.start,
                )
            }
            _ => own(),
        }
    }

    fn symbol(&self, statement: &Statement) -> Symbol {
        let start = self.above(statement.range.start);
        let own = self.line_of(statement.range.start);
        let (signature, signature_range) = self.signature(statement);
        let (kind, name) = match statement.what {
            What::Object(kind) => (kind, self.name(&statement.name)),
            What::Alter => (Kind::Alter, self.name(&statement.name)),
            What::Rows => (Kind::Rows, self.name(&statement.name)),
            _ => (Kind::Query, self.named(start, own).unwrap_or_default()),
        };
        Symbol {
            kind,
            name,
            start,
            end: self.last_line(&statement.range),
            depth: 0,
            signature,
            signature_range,
            is_declaration: statement.is_specification,
        }
    }

    fn members(&self, statement: &Statement, around: &Symbol) -> Vec<Symbol> {
        let members = statement.members.iter().map(|member| {
            let header = member.name.end..member.header_end.max(member.name.end);
            Symbol {
                kind: member.kind,
                name: format!("{}::{}", around.name, self.part(&member.name)),
                start: self.above(member.range.start),
                end: self.last_line(&member.range),
                depth: 1,
                signature: self.collapsed(header.clone()),
                signature_range: header,
                is_declaration: !member.has_body,
            }
        });
        members.collect()
    }

    fn ctes(&self, statement: &Statement, around: &Symbol) -> Vec<Symbol> {
        let ctes = statement.ctes.iter().map(|cte| {
            let name = self.part(&cte.name);
            Symbol {
                kind: Kind::Cte,
                name: match around.name.as_str() {
                    "" => name,
                    around => format!("{around}::{name}"),
                },
                start: self.line_of(cte.range.start),
                end: self.last_line(&cte.range),
                depth: 1,
                signature: String::new(),
                signature_range: cte.name.start..cte.name.start,
                is_declaration: false,
            }
        });
        ctes.collect()
    }
}
