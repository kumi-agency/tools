mod graphql;
mod items;
mod lexer;
mod proto;
mod terraform;

use std::ops::Range;

use crate::errors::{Lines, Unparsed};
use crate::language::Language;
use crate::reader::plural;
use crate::source::{Source, list};
use crate::syntax::{Kind, Symbol};

use items::Item;
use lexer::{Piece, Token};

const MAX_DEPTH: usize = 20;

struct File<'a> {
    source: Source<'a>,
    language: Language,
    pieces: Vec<Piece>,
    items: Vec<Item>,
}

struct Head {
    kind: Kind,
    name: String,
    depth: usize,
    signature: String,
}

pub fn symbols(text: &str, language: Language) -> (Vec<Symbol>, Unparsed) {
    let (pieces, mut errors) = lexer::pieces(text, language);
    let (items, unbalanced) = items::items(text, &pieces, language);
    errors.extend(unbalanced);
    let file = File {
        source: Source::new(text),
        language,
        pieces,
        items,
    };
    let symbols = match language {
        Language::Proto => proto::symbols(&file),
        Language::GraphQl => graphql::symbols(&file),
        _ => terraform::symbols(&file),
    };
    let line = |at: usize| {
        let start = file.source.line_of(at);
        Lines { start, end: start }
    };
    let errors = errors.into_iter().map(line).collect();
    (symbols, Unparsed::among(errors))
}

fn members(noun: &str, names: &[&str]) -> String {
    let count = plural(names.len(), noun);
    match list(names.iter().map(|name| (*name).to_owned()), names.len()) {
        names if names.is_empty() => count,
        names => format!("{count}: {names}"),
    }
}

impl<'a> File<'a> {
    fn of(&self, piece: usize) -> &'a str {
        &self.source.text[self.pieces[piece].range.clone()]
    }

    fn is_word(&self, piece: usize) -> bool {
        self.pieces[piece].token == Token::Word
    }

    fn first_mark(&self, pieces: Range<usize>, mark: u8) -> Option<usize> {
        let mut pieces = pieces;
        pieces.find(|index| self.pieces[*index].is(mark))
    }

    fn unquoted(&self, piece: usize) -> &'a str {
        self.of(piece).trim_matches(['"', '\''])
    }

    fn joined(&self, pieces: Range<usize>) -> String {
        let is_graphql = self.language == Language::GraphQl;
        let mut line = String::new();
        let mut last: Option<&Piece> = None;
        for index in pieces {
            let piece = &self.pieces[index];
            let is_value = last.is_some_and(|last| last.is(b':') || last.is(b'='));
            if is_graphql && piece.token == Token::Text && !is_value {
                continue;
            }
            if let Some(last) = last {
                let is_apart = last.range.end < piece.range.start;
                let is_open = last.is(b'(') || last.is(b'[');
                let is_closed = piece.is(b')') || piece.is(b']') || piece.is(b',');
                let is_listed =
                    is_graphql && piece.starts_line && piece.token == Token::Word && !last.is(b',');
                if is_apart && !is_open && !is_closed {
                    line += if is_listed { ", " } else { " " };
                }
            }
            line += self.of(index);
            last = Some(piece);
        }
        let line = line.trim_start_matches(':').trim_start();
        line.trim_end_matches([';', ',', ' ']).to_owned()
    }

    fn symbol(&self, pieces: &Range<usize>, head: Head) -> Symbol {
        let marks: &[&str] = match self.language {
            Language::Proto => &["//"],
            Language::GraphQl => &["#"],
            _ => &["#", "//"],
        };
        let last = pieces.end.max(pieces.start + 1) - 1;
        let start = self.pieces[pieces.start].range.start;
        let range = start..self.pieces[last].range.end;
        Symbol {
            kind: head.kind,
            name: head.name,
            start: self.source.above(start, marks),
            end: self.source.last_line(&range),
            depth: head.depth,
            signature: head.signature,
            signature_range: start..start,
            is_declaration: false,
        }
    }
}
