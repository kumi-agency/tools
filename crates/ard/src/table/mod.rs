mod class;
mod column;
mod layout;
pub mod select;

use std::hash::RandomState;

use serde::Serialize;

use crate::errors::{Lines, Unparsed};
use crate::language::Language;
use crate::reader::plural;
use crate::syntax::{Kind, Symbol};

use class::{Class, class};
use column::Column;
use layout::{Layout, cell, position_name};

const MANY: usize = 60;
const MIN_ALIKE: usize = 12;
const MAX_EXAMPLE: usize = 40;

#[derive(Debug, Clone, Serialize)]
pub struct Facts {
    pub rows: usize,
    pub header: Option<usize>,
    pub separator: String,
    pub uneven_rows: usize,
    pub first_uneven: Option<usize>,
    #[serde(skip)]
    usual_separator: String,
    #[serde(skip)]
    columns: usize,
    #[serde(skip)]
    example: Vec<String>,
}

#[derive(Debug)]
pub struct Table {
    pub facts: Facts,
    pub symbols: Vec<Symbol>,
    pub unparsed: Unparsed,
}

impl Table {
    pub fn new(text: &str, language: Language) -> Self {
        let layout = Layout::new(text, language);
        let width = layout.names.len();
        let mut columns: Vec<Column> = layout.names.iter().map(|name| Column::new(name)).collect();
        let hasher = RandomState::new();
        let (mut rows, mut uneven_rows, mut first_uneven) = (0, 0, None);
        let mut lines: Option<Lines> = None;
        let mut broken = Vec::new();
        for record in layout.rows(text) {
            rows += 1;
            if record.cells.len() != width {
                uneven_rows += 1;
                first_uneven.get_or_insert(record.line);
            }
            if record.is_broken {
                broken.push(Lines {
                    start: record.line,
                    end: record.last,
                });
            }
            let lines = lines.get_or_insert(Lines {
                start: record.line,
                end: record.last,
            });
            lines.end = record.last;
            for (index, column) in columns.iter_mut().enumerate() {
                let value = record.cells.get(index).map(|range| cell(text, range));
                column.add(value.as_deref().unwrap_or_default(), record.line, &hasher);
            }
        }
        let start = layout.header.unwrap_or(1);
        let lines = lines.unwrap_or(Lines { start, end: start });
        let usual = if language == Language::Tsv {
            "tabs"
        } else {
            "','"
        };
        Self {
            facts: Facts {
                rows,
                header: layout.header,
                separator: layout.separator_name(),
                uneven_rows,
                first_uneven,
                usual_separator: usual.to_owned(),
                columns: width,
                example: (0..width.min(2))
                    .map(|index| match &layout.names[index] {
                        name if name.chars().count() > MAX_EXAMPLE => position_name(index),
                        name => name.clone(),
                    })
                    .collect(),
            },
            symbols: symbols(&layout.names, &columns, lines),
            unparsed: Unparsed::among(broken),
        }
    }
}

fn is_in_series(name: &str, first: &str) -> bool {
    let stem = |name: &str| {
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        (stem.len() < name.len()).then(|| stem.to_owned())
    };
    let is_value = |name: &str| !matches!(class(name), Class::Text | Class::Empty);
    (is_value(name) && is_value(first)) || stem(name).is_some_and(|own| stem(first) == Some(own))
}

fn symbols(names: &[String], columns: &[Column], lines: Lines) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    let mut index = 0;
    while index < columns.len() {
        let like = columns[index..].iter();
        let alike = like
            .take_while(|other| other.is_like(&columns[index]))
            .count();
        let series = names[index..index + alike].iter();
        let series = series.take_while(|name| is_in_series(name, &names[index]));
        let alike = series.count();
        let count = if columns.len() > MANY && alike >= MIN_ALIKE {
            alike
        } else {
            1
        };
        let name = match count {
            1 => names[index].clone(),
            count => format!("{} … {}", names[index], names[index + count - 1]),
        };
        let what = columns[index].described();
        symbols.push(Symbol {
            kind: if count == 1 {
                Kind::Column
            } else {
                Kind::Columns
            },
            name,
            start: lines.start,
            end: lines.end,
            depth: 0,
            signature: match count {
                1 => what,
                count => format!("{count} columns, the first: {what}"),
            },
            signature_range: index + 1..index + count,
            is_declaration: false,
        });
        index += count;
    }
    symbols
}

impl Facts {
    pub fn described(&self) -> String {
        let mut line = format!(
            "{}, {}",
            plural(self.rows, "row"),
            plural(self.columns, "column")
        );
        match self.header {
            None if self.columns > 0 => line += ", no header",
            Some(header) if header > 1 => line += &format!(", header in line {header}"),
            _ => {}
        }
        if self.separator != self.usual_separator {
            line += &format!(", separated by {}", self.separator);
        }
        if let Some(first) = self.first_uneven {
            let rows = plural(self.uneven_rows, "row");
            line += &format!(" | {rows} with more or fewer fields, from line {first} on");
        }
        line
    }

    pub fn example(&self) -> &[String] {
        &self.example
    }
}
