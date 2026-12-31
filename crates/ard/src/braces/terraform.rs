use std::collections::HashSet;
use std::ops::Range;

use super::items::Item;
use super::{File, Head, MAX_DEPTH, Token, members};
use crate::budget::elide_middle;
use crate::reader::on_one_line;
use crate::syntax::{Kind, Symbol};

const MAX_TEXT: usize = 100;
const MOVES: [&str; 3] = ["import", "moved", "removed"];
const TYPES: [&str; 10] = [
    "check",
    "data",
    "ephemeral",
    "locals",
    "module",
    "output",
    "provider",
    "resource",
    "terraform",
    "variable",
];

struct Reader<'a, 'f> {
    file: &'f File<'a>,
    inner: Vec<Vec<usize>>,
}

struct Holder {
    name: String,
    depth: usize,
}

pub fn symbols(file: &File) -> Vec<Symbol> {
    let mut inner = vec![Vec::new(); file.items.len()];
    for (index, item) in file.items.iter().enumerate() {
        if let Some(parent) = item.parent {
            inner[parent].push(index);
        }
    }
    let reader = Reader { file, inner };
    let mut symbols = Vec::new();
    let mut holders: Vec<Option<Holder>> = Vec::with_capacity(file.items.len());
    for (index, item) in file.items.iter().enumerate() {
        let around = item.parent.map(|parent| holders[parent].as_ref());
        let head = match around {
            None => reader.outermost(index, item),
            Some(Some(around)) => reader.nested(index, item, around),
            Some(None) => None,
        };
        let parent = item.parent.map(|parent| &file.items[parent]);
        let is_local = parent.is_some_and(|parent| {
            parent.parent.is_none() && file.word(parent.head.start) == "locals"
        });
        let head = head.or_else(|| {
            let name = reader
                .key(item)
                .filter(|_| is_local && item.body.is_none())?;
            let name = format!("local::{name}");
            Some(Head {
                kind: Kind::Variable,
                signature: name.clone(),
                name,
                depth: 0,
            })
        });
        let is_open = head
            .as_ref()
            .filter(|_| item.body.is_some() && !TYPES.contains(&file.word(item.head.start)));
        holders.push(is_open.map(|head| Holder {
            name: head.name.clone(),
            depth: head.depth,
        }));
        symbols.extend(head.map(|head| file.symbol(&item.pieces, head)));
    }
    symbols
}

impl<'a> File<'a> {
    fn word(&self, piece: usize) -> &'a str {
        let piece = self.pieces.get(piece);
        let piece = piece.filter(|piece| piece.token == Token::Word);
        piece.map_or("", |piece| &self.source.text[piece.range.clone()])
    }
}

impl<'a> Reader<'a, '_> {
    fn key(&self, item: &Item) -> Option<&'a str> {
        let first = item.head.start;
        let is_name = first < item.head.end
            && matches!(self.file.pieces[first].token, Token::Word | Token::Text);
        is_name.then(|| self.file.unquoted(first))
    }

    fn labels(&self, item: &Item) -> Vec<&'a str> {
        let labels = item.head.clone().skip(1);
        let labels = labels.take_while(|index| {
            matches!(self.file.pieces[*index].token, Token::Word | Token::Text)
        });
        labels.map(|index| self.file.unquoted(index)).collect()
    }

    fn keys(&self, index: usize) -> Vec<&'a str> {
        let mut keys: Vec<&str> = Vec::new();
        let mut known = HashSet::new();
        for inner in &self.inner[index] {
            let item = &self.file.items[*inner];
            let key = match self.key(item) {
                Some("dynamic") => self.labels(item).first().copied(),
                key => key,
            };
            if let Some(key) = key.filter(|key| known.insert(*key)) {
                keys.push(key);
            }
        }
        keys
    }

    fn value(&self, index: usize, key: &str) -> Option<Range<usize>> {
        let items = self.inner[index].iter();
        let mut items = items.map(|inner| &self.file.items[*inner]);
        let item = items.find(|item| item.body.is_none() && self.key(item) == Some(key))?;
        let equals = self.file.first_mark(item.head.clone(), b'=')?;
        let value = equals + 1..item.head.end;
        (!value.is_empty()).then_some(value)
    }

    fn expression(&self, index: usize, key: &str) -> Option<String> {
        let value = self.file.joined(self.value(index, key)?);
        Some(elide_middle(&on_one_line(&value), MAX_TEXT).into_owned())
    }

    fn text(&self, index: usize, key: &str) -> Option<String> {
        let value = self.value(index, key)?;
        let text = self.file.of(value.start);
        let text = match text.strip_prefix("<<") {
            Some(heredoc) => heredoc.lines().nth(1)?.trim(),
            None => text.strip_prefix('"')?.trim_end_matches('"'),
        };
        let is_plain = !text.contains("://") || !text.contains('@');
        is_plain.then(|| elide_middle(&on_one_line(text), MAX_TEXT).into_owned())
    }

    fn outermost(&self, index: usize, item: &Item) -> Option<Head> {
        let word = self.key(item)?;
        let head = |kind, name: String, signature: String| {
            Some(Head {
                kind,
                name,
                depth: 0,
                signature,
            })
        };
        if item.body.is_none() {
            let equals = self.file.pieces.get(item.head.start + 1);
            let is_value = item.head.len() > 1 && equals.is_some_and(|next| next.is(b'='));
            return is_value
                .then(|| head(Kind::Variable, word.to_owned(), word.to_owned()))
                .flatten();
        }
        let labels = self.labels(item);
        let keys = || members("key", &self.keys(index));
        let named = |before: &str| {
            let mut name = before.to_owned();
            for label in &labels {
                name += if name.is_empty() { "" } else { "::" };
                name += label;
            }
            name
        };
        if labels.is_empty() {
            let is_move = MOVES.contains(&word);
            return match word {
                "locals" => None,
                _ if is_move => {
                    let ends = ["from", "id", "to"].into_iter().filter_map(|key| {
                        let value = self.expression(index, key)?;
                        Some(format!("{key} {value}"))
                    });
                    let ends = ends.collect::<Vec<_>>().join(" ");
                    head(Kind::Config, word.to_owned(), ends)
                }
                _ => head(Kind::Config, word.to_owned(), keys()),
            };
        }
        match word {
            "resource" => head(Kind::Resource, named(""), keys()),
            "data" => head(Kind::Data, named(word), keys()),
            "module" => {
                let source = self.text(index, "source");
                let from = source.map_or_else(keys, |source| format!("from {source}"));
                head(Kind::Module, named(word), from)
            }
            "variable" => {
                let type_of = self.expression(index, "type");
                let needed = !self.keys(index).contains(&"default");
                let needed = needed.then(|| "required".to_owned());
                let facts: Vec<String> = type_of.into_iter().chain(needed).collect();
                let facts = Some(facts.join(", ")).filter(|facts| !facts.is_empty());
                let about = self.text(index, "description");
                let parts: Vec<String> = facts.into_iter().chain(about).collect();
                head(Kind::Variable, named("var"), parts.join(" | "))
            }
            "output" => {
                let about = self.text(index, "description");
                let about = about.or_else(|| {
                    let value = self.expression(index, "value")?;
                    (!value.contains('"')).then_some(value)
                });
                head(Kind::Output, named(word), about.unwrap_or_default())
            }
            "provider" => {
                let alias = self.text(index, "alias");
                let alias = alias.map_or(String::new(), |alias| format!("alias {alias} | "));
                head(Kind::Provider, named(word), alias + &keys())
            }
            _ => head(Kind::Config, named(word), keys()),
        }
    }

    fn nested(&self, index: usize, item: &Item, around: &Holder) -> Option<Head> {
        let labels = self.labels(item);
        let word = self.key(item).filter(|word| *word != "dynamic")?;
        if item.body.is_none() || labels.is_empty() || around.depth >= MAX_DEPTH {
            return None;
        }
        Some(Head {
            kind: Kind::Config,
            name: format!("{}::{word}::{}", around.name, labels.join("::")),
            depth: around.depth + 1,
            signature: members("key", &self.keys(index)),
        })
    }
}
