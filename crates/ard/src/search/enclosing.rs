use std::path::Path;

use serde::Serialize;

use crate::blocks::LONG;
use crate::content::Content;
use crate::errors::Lines;
use crate::language::Language;
use crate::syntax::{self, Kind, Symbol};
use crate::table::select;

type Context = (usize, usize);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub start: usize,
    pub end: usize,
    pub symbol: Option<Owner>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Owner {
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub end: usize,
}

impl Part {
    pub fn window(n: usize, (before, after): Context, last: usize) -> Self {
        Self {
            start: n.saturating_sub(before).max(1),
            end: n.saturating_add(after).min(last),
            symbol: None,
        }
    }

    fn holds(&self, other: &Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    pub fn longer_symbol(&self) -> Option<&Owner> {
        let symbol = self.symbol.as_ref();
        symbol.filter(|symbol| symbol.start < self.start || self.end < symbol.end)
    }
}

pub struct Source {
    pub text: String,
    pub parts: Vec<Part>,
}

impl Source {
    pub fn new(path: &Path, matches: &[usize], context: Context) -> Option<Self> {
        if Language::of(path).is_some_and(Language::is_table) {
            let source = syntax::read_text(path, &mut Content::open(path).ok()?).ok()?;
            let rows = select::rows_of(&source.text, source.language, matches);
            let parts = rows.into_iter().map(|Lines { start, end }| Part {
                start,
                end,
                symbol: None,
            });
            return Some(Self {
                parts: parts.collect(),
                text: source.text,
            });
        }
        Language::with_symbols(path).ok()?;
        let outline = syntax::parse(path).ok()?;
        let parts = matches
            .iter()
            .map(|n| part_of(&outline.symbols, *n, context, outline.total_lines));
        Some(Self {
            parts: merge(parts),
            text: outline.text,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Around<'a> {
    Whole(&'a Symbol),
    Block { block: &'a Symbol, of: &'a Symbol },
    Long(&'a Symbol),
}

pub fn around(symbols: &[Symbol], n: usize) -> Option<Around<'_>> {
    let length = |symbol: &&Symbol| symbol.end - symbol.start;
    let is_short = |symbol: &&Symbol| length(symbol) < LONG;
    let holding = symbols.iter().filter(|symbol| symbol.holds(n));
    let (blocks, mut named): (Vec<_>, Vec<_>) =
        holding.partition(|symbol| symbol.kind == Kind::Block);
    named.reverse();
    named.sort_by_key(length);
    let innermost = *named.first()?;
    let outer = named.iter().skip(1);
    let outer = outer.take_while(|symbol| symbol.kind.is_code() && is_short(symbol));
    let shown = outer.last().copied().unwrap_or(innermost);
    if is_short(&shown) {
        return Some(Around::Whole(shown));
    }
    let block = blocks.into_iter().filter(is_short).min_by_key(length);
    Some(match block {
        Some(block) => Around::Block {
            block,
            of: innermost,
        },
        None => Around::Long(innermost),
    })
}

fn part_of(symbols: &[Symbol], n: usize, context: Context, last: usize) -> Part {
    let owner = |symbol: &Symbol| Owner {
        kind: symbol.kind,
        name: symbol.name.clone(),
        start: symbol.start,
        end: symbol.end,
    };
    let part = |symbol: &Symbol, owned_by: &Symbol| Part {
        start: symbol.start,
        end: symbol.end,
        symbol: Some(owner(owned_by)),
    };
    match around(symbols, n) {
        None => Part::window(n, context, last),
        Some(Around::Whole(symbol)) if !symbol.kind.is_run() => part(symbol, symbol),
        Some(Around::Block { block, of }) => part(block, of),
        Some(Around::Whole(symbol) | Around::Long(symbol)) => Part {
            symbol: Some(owner(symbol)),
            ..Part::window(n, context, last)
        },
    }
}

pub fn merge(parts: impl Iterator<Item = Part>) -> Vec<Part> {
    let mut merged: Vec<Part> = Vec::new();
    for mut part in parts {
        while let Some(before) = merged.pop_if(|before| part.start <= before.end) {
            let symbol = if part.symbol == before.symbol || before.holds(&part) {
                before.symbol.clone()
            } else if part.holds(&before) {
                part.symbol.clone()
            } else {
                None
            };
            part = Part {
                start: part.start.min(before.start),
                end: part.end.max(before.end),
                symbol,
            };
        }
        merged.push(part);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(kind: Kind, name: &str, start: usize, end: usize) -> Symbol {
        Symbol {
            kind,
            name: name.to_owned(),
            start,
            end,
            depth: 0,
            signature: String::new(),
            signature_range: 0..0,
            is_declaration: false,
        }
    }

    fn shown(symbols: &[Symbol], matches: &[usize]) -> Vec<(usize, usize, Option<String>)> {
        let parts = matches.iter().map(|n| part_of(symbols, *n, (3, 3), 1000));
        let parts = merge(parts).into_iter();
        parts
            .map(|part| {
                let longer = part.longer_symbol().map(|symbol| symbol.name.clone());
                (part.start, part.end, longer)
            })
            .collect()
    }

    #[test]
    fn a_match_brings_the_smallest_whole_that_makes_sense() {
        let symbols = [
            symbol(Kind::Struct, "Small", 5, 9),
            symbol(Kind::Class, "Big", 20, 400),
            symbol(Kind::Method, "Big::short", 30, 50),
            symbol(Kind::Function, "Big::short::inner", 35, 40),
            symbol(Kind::Method, "Big::long", 100, 300),
            symbol(Kind::Block, "Big::long::run", 150, 180),
            symbol(Kind::Block, "Big::long::run::each", 160, 175),
        ];
        let long = || Some("Big::long".to_owned());
        assert_eq!(shown(&symbols, &[1]), [(1, 4, None)]);
        assert_eq!(shown(&symbols, &[7]), [(5, 9, None)]);
        assert_eq!(shown(&symbols, &[36, 48]), [(30, 50, None)]);
        assert_eq!(shown(&symbols, &[165]), [(160, 175, long())]);
        assert_eq!(shown(&symbols, &[152]), [(150, 180, long())]);
        assert_eq!(shown(&symbols, &[165, 178]), [(150, 180, long())]);
        assert_eq!(shown(&symbols, &[200]), [(197, 203, long())]);
        assert_eq!(shown(&symbols, &[200, 205]), [(197, 208, long())]);
        assert_eq!(
            shown(&symbols, &[22, 36]),
            [(19, 25, Some("Big".to_owned())), (30, 50, None)],
            "a window can reach out of the symbol"
        );
        assert_eq!(shown(&symbols, &[999]), [(996, 1000, None)]);
    }
}
