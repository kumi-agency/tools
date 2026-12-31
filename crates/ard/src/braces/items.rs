use std::ops::Range;

use super::lexer::{Piece, Token};
use crate::language::Language;

const DEFINITIONS: [&str; 13] = [
    "directive",
    "enum",
    "extend",
    "fragment",
    "input",
    "interface",
    "mutation",
    "query",
    "scalar",
    "schema",
    "subscription",
    "type",
    "union",
];

#[derive(Debug, Clone)]
pub struct Item {
    pub pieces: Range<usize>,
    pub head: Range<usize>,
    pub body: Option<Range<usize>>,
    pub parent: Option<usize>,
}

enum Open {
    Block(usize),
    Value(u8),
}

struct Walker<'a> {
    text: &'a str,
    pieces: &'a [Piece],
    language: Language,
    items: Vec<Item>,
    open: Vec<(usize, Open)>,
    start: Option<usize>,
    errors: Vec<usize>,
}

pub fn items(text: &str, pieces: &[Piece], language: Language) -> (Vec<Item>, Vec<usize>) {
    let mut walker = Walker {
        text,
        pieces,
        language,
        items: Vec::new(),
        open: Vec::new(),
        start: None,
        errors: Vec::new(),
    };
    for index in 0..pieces.len() {
        walker.step(index);
    }
    walker.finish(pieces.len());
    if let Some((at, _)) = walker.open.first() {
        walker.errors.push(pieces[*at].range.start);
    }
    for (_, open) in std::mem::take(&mut walker.open) {
        if let Open::Block(item) = open {
            walker.close(item, pieces.len(), pieces.len());
        }
    }
    (walker.items, walker.errors)
}

impl Walker<'_> {
    fn is_inside(&self) -> bool {
        matches!(self.open.last(), Some((_, Open::Value(_))))
    }

    fn finish(&mut self, end: usize) {
        let Some(start) = self.start.take() else {
            return;
        };
        self.items.push(Item {
            pieces: start..end,
            head: start..end,
            body: None,
            parent: self.around(),
        });
    }

    fn around(&self) -> Option<usize> {
        self.open.iter().rev().find_map(|(_, open)| match open {
            Open::Block(item) => Some(*item),
            Open::Value(_) => None,
        })
    }

    fn close(&mut self, item: usize, body_end: usize, end: usize) {
        let item = &mut self.items[item];
        if let Some(body) = &mut item.body {
            body.end = body_end;
        }
        item.pieces.end = end;
    }

    fn step(&mut self, index: usize) {
        let piece = &self.pieces[index];
        let is_inside = self.is_inside();
        if !is_inside && self.ends_before(index) {
            self.finish(index);
        }
        match piece.token {
            Token::Mark(mark @ (b'(' | b'[')) => {
                self.start.get_or_insert(index);
                let end = if mark == b'(' { b')' } else { b']' };
                self.open.push((index, Open::Value(end)));
            }
            Token::Mark(b'{') => {
                let head = self.start.unwrap_or(index)..index;
                let mut before = self.pieces[head.clone()].iter();
                let has_value = before.any(|piece| piece.is(b'='));
                if is_inside || (has_value && !self.is_group(&head)) {
                    self.open.push((index, Open::Value(b'}')));
                    return;
                }
                self.start = None;
                self.items.push(Item {
                    pieces: head.start..index + 1,
                    head,
                    body: Some(index + 1..index + 1),
                    parent: self.around(),
                });
                let item = self.items.len() - 1;
                self.open.push((index, Open::Block(item)));
            }
            Token::Mark(mark @ (b')' | b']')) => match self.open.last() {
                Some((_, Open::Value(end))) if *end == mark => {
                    self.open.pop();
                }
                _ => self.errors.push(piece.range.start),
            },
            Token::Mark(b'}') => self.close_brace(index),
            Token::Mark(b';') if !is_inside => {
                let end = index + usize::from(self.start.is_some());
                self.finish(end);
            }
            _ => {
                self.start.get_or_insert(index);
            }
        }
    }

    fn is_group(&self, head: &Range<usize>) -> bool {
        let mut first = self.pieces[head.clone()].iter().take(2);
        self.language == Language::Proto
            && first.any(|piece| &self.text[piece.range.clone()] == "group")
    }

    fn close_brace(&mut self, index: usize) {
        let at = self.pieces[index].range.start;
        while let Some((_, Open::Value(b')' | b']'))) = self.open.last() {
            self.open.pop();
            self.errors.push(at);
        }
        match self.open.last() {
            Some((_, Open::Block(item))) => {
                let item = *item;
                self.finish(index);
                self.open.pop();
                self.close(item, index, index + 1);
            }
            Some(_) => {
                self.open.pop();
                if self.language == Language::Proto && !self.is_inside() {
                    self.finish(index + 1);
                }
            }
            None => self.errors.push(at),
        }
    }

    fn ends_before(&self, index: usize) -> bool {
        let (piece, Some(start)) = (&self.pieces[index], self.start) else {
            return false;
        };
        if !piece.starts_line || piece.is(b'{') {
            return false;
        }
        match self.language {
            Language::Terraform => true,
            Language::GraphQl => {
                let word = &self.text[piece.range.clone()];
                let is_start = match piece.token {
                    Token::Word => DEFINITIONS.contains(&word),
                    Token::Text => true,
                    Token::Mark(_) => false,
                };
                let mut head = self.pieces[start..index].iter();
                self.open.is_empty()
                    && is_start
                    && head.any(|piece| {
                        piece.token != Token::Text && &self.text[piece.range.clone()] != "extend"
                    })
            }
            _ => false,
        }
    }
}
