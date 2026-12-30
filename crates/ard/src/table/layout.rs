use std::borrow::Cow;
use std::ops::Range;

use super::class::{Class, class};
use crate::language::Language;

const SAMPLED: usize = 100;
const MAX_NAME: usize = 100;
const MAX_QUOTED: usize = 1024 * 1024;
const YEARS: Range<u32> = 1800..2200;

#[derive(Debug, Clone)]
pub struct Record {
    pub start: usize,
    pub line: usize,
    pub last: usize,
    pub cells: Vec<Range<usize>>,
    pub is_broken: bool,
}

#[derive(Debug, Clone)]
pub struct Records<'a> {
    bytes: &'a [u8],
    separator: u8,
    at: usize,
    line: usize,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub separator: u8,
    pub names: Vec<String>,
    pub header: Option<usize>,
    pub first: usize,
    first_line: usize,
}

impl<'a> Records<'a> {
    pub fn new(text: &'a str, separator: u8) -> Self {
        Self {
            bytes: text.as_bytes(),
            separator,
            at: if text.starts_with('\u{FEFF}') { 3 } else { 0 },
            line: 1,
        }
    }

    fn ends_cell(&self, at: usize) -> bool {
        match self.bytes.get(at) {
            None | Some(b'\n') => true,
            Some(b'\r') => matches!(self.bytes.get(at + 1), None | Some(b'\n')),
            Some(byte) => *byte == self.separator,
        }
    }

    fn quoted_end(&self, start: usize) -> Option<usize> {
        let end = self.bytes.len().min(start + MAX_QUOTED);
        let mut at = start + 1;
        while at < end {
            if self.bytes[at] == b'"' {
                if self.ends_cell(at + 1) {
                    return Some(at + 1);
                }
                at += usize::from(self.bytes.get(at + 1) == Some(&b'"'));
            }
            at += 1;
        }
        None
    }

    fn plain_end(&self, start: usize) -> usize {
        let rest = self.bytes[start..].iter();
        let wanted = |byte: &&u8| **byte != self.separator && **byte != b'\n';
        let end = start + rest.take_while(wanted).count();
        let is_return = end > start && self.bytes[end - 1] == b'\r' && self.ends_cell(end - 1);
        end - usize::from(is_return)
    }
}

impl Iterator for Records<'_> {
    type Item = Record;

    fn next(&mut self) -> Option<Record> {
        if self.at >= self.bytes.len() {
            return None;
        }
        let mut record = Record {
            start: self.at,
            line: self.line,
            last: self.line,
            cells: Vec::new(),
            is_broken: false,
        };
        loop {
            let rest = self.bytes[self.at..].iter();
            let spaces = rest.take_while(|byte| **byte == b' ').count();
            let start = self.at + spaces;
            let mut end = None;
            if self.bytes.get(start) == Some(&b'"') {
                end = self.quoted_end(start);
                record.is_broken |= end.is_none();
            }
            let (start, end) = match end {
                Some(end) => {
                    let breaks = self.bytes[start..end].iter();
                    self.line += breaks.filter(|byte| **byte == b'\n').count();
                    (start, end)
                }
                None => (self.at, self.plain_end(self.at)),
            };
            record.cells.push(start..end);
            self.at = end;
            if self.bytes.get(end) == Some(&self.separator) {
                self.at += 1;
                continue;
            }
            if self.bytes.get(self.at) == Some(&b'\r') {
                self.at += 1;
            }
            self.at += 1;
            record.last = self.line;
            self.line += 1;
            return Some(record);
        }
    }
}

impl Record {
    pub fn is_blank(&self, text: &str) -> bool {
        matches!(&self.cells[..], [one] if text[one.clone()].trim().is_empty())
    }
}

pub fn cell<'a>(text: &'a str, range: &Range<usize>) -> Cow<'a, str> {
    let written = &text[range.clone()];
    let inside = written.strip_prefix('"').filter(|_| written.len() > 1);
    match inside.and_then(|inside| inside.strip_suffix('"')) {
        Some(inside) if inside.contains("\"\"") => Cow::Owned(inside.replace("\"\"", "\"")),
        Some(inside) => Cow::Borrowed(inside),
        None => Cow::Borrowed(written.trim()),
    }
}

fn sample(text: &str, separator: u8) -> Vec<Record> {
    let records = Records::new(text, separator);
    let filled = records.filter(|record| !record.is_blank(text));
    filled.take(SAMPLED).collect()
}

fn usual_width(records: &[Record]) -> (usize, usize) {
    let widths = records.iter().map(|record| record.cells.len());
    let mut counts: Vec<(usize, usize)> = Vec::new();
    for width in widths {
        match counts.iter_mut().find(|(other, _)| *other == width) {
            Some((_, count)) => *count += 1,
            None => counts.push((width, 1)),
        }
    }
    let best = counts
        .into_iter()
        .max_by_key(|(width, count)| (*count, *width));
    best.unwrap_or((1, 0))
}

fn told_separator(text: &str) -> Option<u8> {
    let first = text.trim_start_matches('\u{FEFF}').lines().next()?;
    let told = first.trim_matches('"').strip_prefix("sep=")?;
    told.bytes().next()
}

fn separator(text: &str, language: Language) -> u8 {
    let usual = if language == Language::Tsv {
        b'\t'
    } else {
        b','
    };
    if let Some(told) = told_separator(text) {
        return told;
    }
    let mut best = (usual, 0);
    for candidate in *b",\t;|" {
        let records = sample(text, candidate);
        let (width, count) = usual_width(&records);
        if width < 2 {
            continue;
        }
        let is_usual = usize::from(candidate == usual);
        let score = count * 1000 / records.len() + 5 * width.min(50) + 20 * is_usual;
        if score > best.1 {
            best = (candidate, score);
        }
    }
    best.0
}

impl Layout {
    pub fn new(text: &str, language: Language) -> Self {
        let separator = separator(text, language);
        let mut records = sample(text, separator);
        if told_separator(text).is_some() {
            records.remove(0);
        }
        let (width, _) = usual_width(&records);
        let above = records
            .iter()
            .take_while(|record| record.cells.len() != width);
        let above = above.count();
        let records = &records[above.min(records.len())..];
        let Some((first, body)) = records.split_first() else {
            return Self {
                separator,
                names: Vec::new(),
                header: None,
                first: text.len(),
                first_line: 1,
            };
        };
        let is_header = is_header(text, first, body);
        let names = first.cells.iter().enumerate().map(|(index, range)| {
            let name = cell(text, range);
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            match name.as_str() {
                "" => position_name(index),
                _ if !is_header => position_name(index),
                _ => name,
            }
        });
        Self {
            separator,
            names: names.collect(),
            header: is_header.then_some(first.line),
            first: if is_header {
                first.last_byte(text)
            } else {
                first.start
            },
            first_line: if is_header {
                first.last + 1
            } else {
                first.line
            },
        }
    }

    pub fn rows<'a>(&self, text: &'a str) -> impl Iterator<Item = Record> + use<'a> {
        let records = Records {
            at: self.first,
            line: self.first_line,
            ..Records::new(text, self.separator)
        };
        let is_single = self.names.len() < 2;
        records.filter(move |record| is_single || !record.is_blank(text))
    }

    pub fn separator_name(&self) -> String {
        match self.separator {
            b'\t' => "tabs".to_owned(),
            other => format!("'{}'", char::from(other)),
        }
    }
}

impl Record {
    fn last_byte(&self, text: &str) -> usize {
        let end = self.cells.last().map_or(self.start, |cell| cell.end);
        let rest = &text[end..];
        end + rest.find('\n').map_or(rest.len(), |at| at + 1)
    }
}

pub fn position_name(index: usize) -> String {
    format!("c{}", index + 1)
}

fn is_header(text: &str, first: &Record, body: &[Record]) -> bool {
    let names: Vec<Cow<str>> = first.cells.iter().map(|range| cell(text, range)).collect();
    let is_year = |name: &str| name.parse().is_ok_and(|year| YEARS.contains(&year));
    let is_plain = |class: Class| matches!(class, Class::Text | Class::Empty);
    let mut score = 0;
    let mut is_repeated = false;
    for (index, name) in names.iter().enumerate() {
        let cells = body.iter().filter_map(|record| record.cells.get(index));
        let below: Vec<Cow<str>> = cells.map(|range| cell(text, range)).collect();
        let filled = below.iter().map(|cell| class(cell));
        let filled: Vec<Class> = filled.filter(|class| *class != Class::Empty).collect();
        let own = class(name);
        if own == Class::Empty || is_year(name) || filled.is_empty() {
            continue;
        }
        is_repeated |= own == Class::Text && below.iter().filter(|cell| *cell == name).count() > 1;
        let same = filled.iter().filter(|class| **class == own).count();
        let is_same = same * 2 > filled.len();
        let is_other = filled.iter().filter(|class| !is_plain(**class)).count() * 2 > filled.len();
        if !is_plain(own) && is_same {
            score -= 1;
        } else if is_other && !is_same {
            score += 1;
        }
    }
    let mut sorted: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let is_short = names.iter().all(|name| name.chars().count() <= MAX_NAME);
    let is_distinct = sorted.len() == names.len() && is_short;
    let has_text = names
        .iter()
        .any(|name| class(name) == Class::Text || is_year(name));
    score > 0 || (score == 0 && has_text && is_distinct && !is_repeated)
}
