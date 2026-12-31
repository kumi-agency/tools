mod flow;
mod ini;
mod json;
mod parts;
mod toml;
mod xml;
mod yaml;

use std::ops::Range;

use crate::language::Language;
pub use parts::Parts;

#[derive(Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub errors: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub key: Range<usize>,
    pub shape: Shape,
    pub range: Range<usize>,
    pub value: usize,
    pub parent: Option<usize>,
    pub count: usize,
    pub next: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Map,
    List,
    Value,
}

pub fn parse(text: &str, language: Language) -> Tree {
    match language {
        Language::Yaml => yaml::parse(text),
        Language::Toml => toml::parse(text),
        Language::Ini => ini::parse(text),
        Language::Xml => xml::parse(text),
        _ => json::parse(text),
    }
}

#[derive(Debug, Default)]
struct Builder {
    tree: Tree,
    open: Vec<usize>,
}

impl Builder {
    fn open(&mut self, key: Range<usize>, start: usize, value: usize, shape: Shape) -> usize {
        let index = self.tree.nodes.len();
        let parent = self.open.last().copied();
        if let Some(parent) = parent {
            self.tree.nodes[parent].count += 1;
        }
        self.tree.nodes.push(Node {
            key,
            shape,
            range: start..value.max(start),
            value,
            parent,
            count: 0,
            next: index + 1,
        });
        self.open.push(index);
        index
    }

    fn close(&mut self, end: usize) {
        if let Some(index) = self.open.pop() {
            let next = self.tree.nodes.len();
            let node = &mut self.tree.nodes[index];
            node.range.end = node.range.end.max(end);
            node.next = next;
        }
    }

    fn close_to(&mut self, depth: usize, end: usize) {
        while self.open.len() > depth {
            self.close(end);
        }
    }

    fn innermost(&mut self) -> Option<&mut Node> {
        let index = *self.open.last()?;
        Some(&mut self.tree.nodes[index])
    }

    fn error(&mut self, at: usize) {
        self.tree.errors.push(at);
    }

    fn finish(mut self, end: usize) -> Tree {
        self.close_to(0, end);
        self.tree
    }
}

impl Tree {
    pub fn children(&self, parent: Option<usize>) -> impl Iterator<Item = usize> {
        let (mut index, end) = match parent {
            Some(parent) => (parent + 1, self.nodes[parent].next),
            None => (0, self.nodes.len()),
        };
        std::iter::from_fn(move || {
            let current = index;
            (current < end).then(|| {
                index = self.nodes[current].next;
                current
            })
        })
    }
}

pub fn plain_key(key: &str) -> String {
    let quoted = key.len() >= 2 && key.starts_with(['"', '\'']) && key.ends_with(&key[..1]);
    if !quoted {
        return key.to_owned();
    }
    let inside = &key[1..key.len() - 1];
    if key.starts_with('\'') {
        return inside.replace("''", "'");
    }
    serde_json::from_str(key).unwrap_or_else(|_| inside.to_owned())
}
