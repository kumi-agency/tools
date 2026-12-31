use std::ops::Range;

use super::{Builder, Shape, Tree};

struct Scanner<'a> {
    text: &'a str,
    builder: Builder,
    is_plist: bool,
    key: Option<(Range<usize>, usize)>,
}

pub(super) fn parse(text: &str) -> Tree {
    let mut scanner = Scanner {
        text,
        builder: Builder::default(),
        is_plist: false,
        key: None,
    };
    let mut at = 0;
    while let Some(length) = text[at..].find('<') {
        at = scanner.markup(at + length);
    }
    if let Some(open) = scanner.builder.open.first() {
        let start = scanner.builder.tree.nodes[*open].range.start;
        scanner.builder.error(start);
    }
    if scanner.builder.tree.nodes.is_empty() && !text.trim().is_empty() {
        scanner.builder.error(0);
    }
    let mut tree = scanner.builder.finish(text.len());
    let mut first: Vec<Option<Range<usize>>> = vec![None; tree.nodes.len()];
    let mut is_mixed = vec![false; tree.nodes.len()];
    for node in &tree.nodes {
        if let Some(parent) = node.parent {
            let tag = first[parent].get_or_insert_with(|| node.key.clone());
            is_mixed[parent] |= text[tag.clone()] != text[node.key.clone()];
        }
    }
    for (node, is_mixed) in tree.nodes.iter_mut().zip(is_mixed) {
        node.shape = match node.count {
            0 => Shape::Value,
            1 => Shape::Map,
            _ if is_mixed => Shape::Map,
            _ => Shape::List,
        };
    }
    tree
}

pub(super) fn attributes(tag: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = tag;
    std::iter::from_fn(move || {
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        rest = after;
        let name = name.trim();
        Some((name.rsplit(':').next().unwrap_or(name), value))
    })
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.') || byte >= 0x80
}

impl Scanner<'_> {
    fn after(&mut self, start: usize, from: usize, wanted: &str) -> usize {
        match self.text[from..].find(wanted) {
            Some(length) => from + length + wanted.len(),
            None => {
                self.builder.error(start);
                self.text.len()
            }
        }
    }

    fn markup(&mut self, start: usize) -> usize {
        let rest = &self.text[start..];
        if rest.starts_with("<!--") {
            return self.after(start, start + 4, "-->");
        }
        if rest.starts_with("<![CDATA[") {
            return self.after(start, start + 9, "]]>");
        }
        if rest.starts_with("<?") {
            return self.after(start, start + 2, "?>");
        }
        if rest.starts_with("<!") {
            let end = rest.find('>').unwrap_or(rest.len());
            return match rest[..end].contains('[') {
                true => {
                    let end = self.after(start, start, "]");
                    self.after(start, end, ">")
                }
                false => self.after(start, start, ">"),
            };
        }
        let bytes = self.text.as_bytes();
        let is_end = rest.starts_with("</");
        let name = start + 1 + usize::from(is_end);
        let length = bytes[name..].iter().take_while(|byte| is_name(**byte));
        let name = name..name + length.count();
        if name.is_empty() {
            self.builder.error(start);
            return start + 1;
        }
        if is_end {
            let end = self.after(start, name.end, ">");
            self.close(start, &name, end);
            return end;
        }
        let Some((end, is_empty)) = self.tag_end(name.end) else {
            self.builder.error(start);
            return name.end;
        };
        self.open(start, name, end, is_empty);
        end
    }

    fn tag_end(&self, from: usize) -> Option<(usize, bool)> {
        let bytes = self.text.as_bytes();
        let mut at = from;
        let mut quote = None;
        while let Some(&byte) = bytes.get(at) {
            at += 1;
            match (quote, byte) {
                (Some(open), _) if open == byte => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(byte),
                (None, b'>') => return Some((at, bytes[at - 2] == b'/')),
                (None, b'<') => return None,
                _ => {}
            }
        }
        None
    }

    fn open(&mut self, start: usize, name: Range<usize>, end: usize, is_empty: bool) {
        let tag = &self.text[name.clone()];
        if self.builder.tree.nodes.is_empty() {
            self.is_plist = tag == "plist";
        }
        if self.is_plist && tag == "key" && !is_empty {
            let length = self.text[end..].find('<').unwrap_or_default();
            self.key = (length > 0).then_some((end..end + length, start));
            return;
        }
        let (key, start) = self.key.take().unwrap_or((name, start));
        self.builder.open(key, start, end, Shape::Value);
        if is_empty {
            self.builder.close(end);
        }
    }

    fn close(&mut self, start: usize, name: &Range<usize>, end: usize) {
        const MAX_AROUND: usize = 100;
        let wanted = &self.text[name.clone()];
        if self.is_plist && wanted == "key" {
            return;
        }
        let tag_of = |index: usize| {
            let node = &self.builder.tree.nodes[index];
            let tag = &self.text[node.range.start + 1..];
            if tag.starts_with("key>") && self.is_plist {
                let at = node.key.end + "</key>".len();
                let tag = self.text.get(at..).unwrap_or_default().trim_start();
                return tag.trim_start_matches('<');
            }
            tag
        };
        let is_wanted = |index: &usize| {
            let rest = tag_of(*index).strip_prefix(wanted);
            rest.is_some_and(|rest| !rest.bytes().next().is_some_and(is_name))
        };
        let open = &self.builder.open;
        let around = open.iter().rev().take(MAX_AROUND).position(is_wanted);
        let Some(skipped) = around else {
            self.builder.error(start);
            return;
        };
        let depth = open.len() - skipped;
        if skipped > 0 {
            self.builder.error(start);
        }
        self.builder.close_to(depth, start);
        self.builder.close(end);
    }
}
