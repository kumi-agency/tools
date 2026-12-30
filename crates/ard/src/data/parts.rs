use std::collections::HashMap;
use std::ops::Range;

use super::{Node, Shape, Tree, plain_key};
use crate::budget::elide_middle;
use crate::errors::{Lines, Unparsed};
use crate::language::Language;
use crate::reader::on_one_line;
use crate::syntax::{Kind, Symbol};

const LINES_PER_ENTRY: usize = 8;
const MIN_ENTRIES: usize = 12;
const MAX_ENTRIES: usize = 150;
const LINE_BYTES: usize = 80;
const MIN_LINES: usize = 3;
const MIN_SHARE: usize = 120;
const MIN_TEXT_LINES: usize = 5;
const MAX_ITEMS: usize = 30;
const MAX_NAME: usize = 60;
const MAX_NAMES: usize = 100;
const MAX_SAMPLED: usize = 50;

const LABELS: [&str; 5] = ["name", "title", "id", "uses", "kind"];

#[derive(Debug)]
pub struct Parts {
    tree: Tree,
    language: Language,
    positions: Vec<usize>,
    lines: Vec<usize>,
    roots: usize,
    length: usize,
}

impl Parts {
    pub fn new(text: &str, language: Language) -> Self {
        let tree = super::parse(text, language);
        let mut counts = vec![0; tree.nodes.len()];
        let mut roots = 0;
        let position = |node: &Node| {
            let count = node.parent.map_or(&mut roots, |parent| &mut counts[parent]);
            *count += 1;
            *count - 1
        };
        let positions = tree.nodes.iter().map(position).collect();
        let breaks = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
        Self {
            language,
            positions,
            lines: std::iter::once(0)
                .chain(breaks.map(|(index, _)| index + 1))
                .collect(),
            roots,
            length: text.len(),
            tree,
        }
    }

    pub fn unparsed(&self) -> Unparsed {
        let lines = self.tree.errors.iter().map(|at| {
            let line = self.line_of(*at);
            Lines {
                start: line,
                end: line,
            }
        });
        Unparsed::among(lines.collect())
    }

    fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|start| *start <= at)
    }

    fn lines_of(&self, range: &Range<usize>) -> Lines {
        let start = self.line_of(range.start);
        let last = range.end.saturating_sub(1).max(range.start);
        Lines {
            start,
            end: self.line_of(last),
        }
    }

    fn weight(&self, range: &Range<usize>) -> usize {
        let lines = self.lines_of(range);
        (lines.end - lines.start + 1).max(range.len() / LINE_BYTES)
    }

    fn node(&self, index: usize) -> &Node {
        &self.tree.nodes[index]
    }

    fn root(&self) -> Option<usize> {
        let is_one = self.roots == 1 && self.node(0).key.is_empty();
        is_one.then_some(0)
    }

    fn key(&self, index: usize, text: &str) -> Option<String> {
        let key = &text[self.node(index).key.clone()];
        if key.is_empty() {
            return None;
        }
        Some(match self.language {
            Language::Toml => super::toml::plain_name(key),
            Language::Ini => key.replace("\\:", ":").replace("\\=", "="),
            _ => plain_key(key),
        })
    }

    fn step(&self, index: usize, text: &str) -> String {
        self.key(index, text)
            .unwrap_or_else(|| format!("[{}]", self.positions[index]))
    }

    fn depth(&self, index: usize) -> usize {
        std::iter::successors(self.node(index).parent, |index| self.node(*index).parent).count()
    }

    fn name(&self, index: usize, text: &str) -> String {
        let mut steps = Vec::new();
        let mut current = Some(index);
        while let Some(index) = current.filter(|index| Some(*index) != self.root()) {
            steps.push(index);
            current = self.node(index).parent;
        }
        let mut name = String::new();
        for index in steps.into_iter().rev() {
            if !name.is_empty() && !self.node(index).key.is_empty() {
                name += "::";
            }
            name += &self.step(index, text);
        }
        name
    }

    fn plain_value(&self, index: usize, text: &str) -> Option<String> {
        let node = self.node(index);
        let value = text[node.value..node.range.end].trim();
        let is_plain = node.shape == Shape::Value
            && !value.is_empty()
            && !value.contains('\n')
            && !value.starts_with(['&', '*', '!', '|', '>']);
        is_plain.then(|| plain_key(value))
    }

    fn child(&self, index: usize, key: &str, text: &str) -> Option<usize> {
        let mut children = self.tree.children(Some(index));
        children.find(|child| {
            let written = &text[self.node(*child).key.clone()];
            written.trim_matches(['"', '\'']) == key
        })
    }

    fn label(&self, index: usize, text: &str) -> Option<String> {
        let node = self.node(index);
        if node.shape != Shape::Map || !node.key.is_empty() {
            return None;
        }
        let value = |index, key| self.plain_value(self.child(index, key, text)?, text);
        if let (Some(kind), Some(about)) =
            (value(index, "kind"), self.child(index, "metadata", text))
            && let Some(name) = value(about, "name")
        {
            return Some(format!("{kind} {name}"));
        }
        let labels = LABELS.iter().filter_map(|key| value(index, key));
        let mut telling = labels.filter(|label| label.contains(|c: char| !c.is_ascii_digit()));
        telling.next()
    }

    pub fn symbols(&self, text: &str) -> Vec<Symbol> {
        let outermost: Vec<usize> = self.tree.children(self.root()).collect();
        let whole = self.weight(&(0..self.length));
        let allowed = (whole / LINES_PER_ENTRY).clamp(MIN_ENTRIES, MAX_ENTRIES);
        let mut listed = vec![false; self.tree.nodes.len()];
        let min = MIN_LINES.max(whole / MIN_SHARE);
        if outermost
            .iter()
            .any(|index| self.node(*index).key.is_empty())
        {
            for index in self.items_worth_listing(&outermost, min, text) {
                listed[index] = true;
            }
        } else {
            self.list_outermost(&outermost, &mut listed);
        }
        self.list_inner(&outermost, allowed, min, &mut listed, text);

        let mut symbols = Vec::new();
        let mut together: Vec<usize> = Vec::new();
        let mut items: HashMap<Option<usize>, String> = HashMap::new();
        for &index in &outermost {
            if !listed[index] {
                together.push(index);
                continue;
            }
            symbols.extend(self.joints(&together, text));
            together.clear();
            let mut around = vec![index];
            for inner in index..self.node(index).next {
                while around
                    .last()
                    .is_some_and(|last| self.node(*last).next <= inner)
                {
                    around.pop();
                }
                if listed[inner] {
                    let depth = around.iter().filter(|outer| **outer != inner).count();
                    symbols.push(self.entry(inner, depth, &listed, &mut items, text));
                    if inner != index {
                        around.push(inner);
                    }
                }
            }
        }
        symbols.extend(self.joints(&together, text));
        symbols
    }

    fn list_outermost(&self, outermost: &[usize], listed: &mut [bool]) {
        let mut min = 2;
        loop {
            let is_long = |index: &&usize| self.is_long(**index, min);
            let long: Vec<usize> = outermost.iter().filter(is_long).copied().collect();
            if long.len() <= MAX_ENTRIES {
                for index in long {
                    listed[index] = true;
                }
                return;
            }
            min *= 2;
        }
    }

    fn is_long(&self, index: usize, min: usize) -> bool {
        let node = self.node(index);
        let min = match node.shape {
            Shape::Value => min.max(MIN_TEXT_LINES),
            Shape::List
                if self
                    .tree
                    .children(Some(index))
                    .all(|item| self.node(item).shape == Shape::Value) =>
            {
                min.max(MIN_TEXT_LINES)
            }
            _ => min,
        };
        let weight = match node.shape {
            Shape::Value => {
                let lines = self.lines_of(&node.range);
                lines.end - lines.start + 1
            }
            _ => self.weight(&node.range),
        };
        weight >= min
    }

    fn list_inner(
        &self,
        outermost: &[usize],
        allowed: usize,
        min: usize,
        listed: &mut [bool],
        text: &str,
    ) {
        let mut left = allowed;
        let is_listed = |index: &&usize| listed[**index];
        let mut level: Vec<usize> = outermost.iter().filter(is_listed).copied().collect();
        while !level.is_empty() {
            let mut parts: Vec<(usize, Vec<usize>)> = level
                .iter()
                .map(|index| (*index, self.worth_listing(*index, left, min, text)))
                .collect();
            parts.sort_by_key(|(index, inner)| (inner.len(), *index));
            level.clear();
            for (_, inner) in parts {
                if inner.len() <= left {
                    left -= inner.len();
                    for index in &inner {
                        listed[*index] = true;
                    }
                    level.extend(inner);
                }
            }
        }
    }

    fn worth_listing(&self, index: usize, max: usize, min: usize, text: &str) -> Vec<usize> {
        let children = self.tree.children(Some(index));
        if self.node(index).shape == Shape::Map {
            let long = children.filter(|child| self.is_long(*child, min));
            return long.take(max + 1).collect();
        }
        let items: Vec<usize> = children.collect();
        self.items_worth_listing(&items, min, text)
    }

    fn items_worth_listing(&self, items: &[usize], min: usize, text: &str) -> Vec<usize> {
        if items.len() > MAX_ITEMS {
            return Vec::new();
        }
        let items = items.iter().copied();
        let items: Vec<usize> = items
            .filter(|item| self.node(*item).shape != Shape::Value)
            .collect();
        let mut described = items.iter().map(|item| {
            let label = self.label(*item, text);
            (label, self.described(*item, text))
        });
        let first = described.next();
        let is_told = items.len() == 1 || described.any(|other| Some(other) != first);
        if is_told && items.iter().any(|item| self.is_long(*item, min)) {
            items
        } else {
            Vec::new()
        }
    }

    fn joints(&self, together: &[usize], text: &str) -> Vec<Symbol> {
        if self.language != Language::Ini {
            return self.joint(together, text).into_iter().collect();
        }
        let mut symbols = Vec::new();
        let mut rest = together;
        while !rest.is_empty() {
            let mut chars = 0;
            let fitting = rest.iter().take_while(|index| {
                chars += shown(&self.step(**index, text)).chars().count() + 2;
                chars <= MAX_NAMES
            });
            let (one, others) = rest.split_at(fitting.count().max(1));
            symbols.extend(self.joint(one, text));
            rest = others;
        }
        symbols
    }

    fn joint(&self, together: &[usize], text: &str) -> Option<Symbol> {
        let (first, last) = (*together.first()?, *together.last()?);
        let range = self.node(first).range.start..self.node(last).range.end;
        let is_items = self.node(first).key.is_empty();
        let signature = if is_items {
            self.items(together.iter().copied(), together.len(), text)
        } else {
            match shorten(together.iter().map(|index| self.step(*index, text))) {
                (names, true) => format!("{names} | {} keys", together.len()),
                (names, false) => names,
            }
        };
        let is_one = together.len() == 1;
        Some(Symbol {
            kind: match (is_items, is_one) {
                (true, true) => Kind::Item,
                (true, false) => Kind::Items,
                (false, true) => Kind::Key,
                (false, false) => Kind::Keys,
            },
            name: if is_one {
                self.name(first, text)
            } else {
                String::new()
            },
            ..self.symbol(first, range, signature, text)
        })
    }

    fn entry(
        &self,
        index: usize,
        depth: usize,
        listed: &[bool],
        items: &mut HashMap<Option<usize>, String>,
        text: &str,
    ) -> Symbol {
        let node = self.node(index);
        let range = node.range.clone();
        let mut children = self.tree.children(Some(index));
        let is_complete = self.node(index).count > 0 && children.all(|child| listed[child]);
        let described = self.described(index, text);
        let is_known = node.key.is_empty() && items.get(&node.parent) == Some(&described);
        if node.key.is_empty() {
            items.insert(node.parent, described.clone());
        }
        let what = if is_complete || is_known {
            self.count(index)
        } else {
            described
        };
        let mut signature = shown(&self.step(index, text));
        if let Some(label) = self.label(index, text) {
            signature += &format!(" {}", shown(&label));
        }
        Symbol {
            depth,
            ..self.symbol(index, range, format!("{signature} | {what}"), text)
        }
    }

    fn symbol(&self, index: usize, range: Range<usize>, signature: String, text: &str) -> Symbol {
        let lines = self.lines_of(&range);
        Symbol {
            kind: if self.node(index).key.is_empty() {
                Kind::Item
            } else {
                Kind::Key
            },
            name: self.name(index, text),
            start: self.above(range.start, lines.start, text),
            end: lines.end,
            depth: 0,
            signature,
            signature_range: range.start..range.start,
            is_declaration: false,
        }
    }

    fn above(&self, at: usize, line: usize, text: &str) -> usize {
        let start_of = |line: usize| self.lines[line - 1];
        let indent = &text[start_of(line)..at];
        if !indent.trim().is_empty() {
            return line;
        }
        let is_comment = |line: &usize| {
            let above = text[start_of(*line)..start_of(*line + 1)].strip_prefix(indent);
            above.is_some_and(|above| match self.language {
                Language::Json => above.starts_with("//"),
                Language::Ini => above.starts_with(['#', ';', '!']),
                _ => above.starts_with('#') && !above.starts_with("#!"),
            })
        };
        let above = (1..line).rev().take_while(is_comment);
        above.last().unwrap_or(line)
    }

    fn count(&self, index: usize) -> String {
        let node = self.node(index);
        let what = match node.shape {
            Shape::Map => "key",
            Shape::List => "item",
            Shape::Value => return "text".to_owned(),
        };
        let plural = if node.count == 1 { "" } else { "s" };
        format!("{} {what}{plural}", node.count)
    }

    fn described(&self, index: usize, text: &str) -> String {
        let node = self.node(index);
        match node.shape {
            Shape::Map if node.count > 0 => {
                let children = self.tree.children(Some(index));
                let (names, _) = shorten(children.map(|child| self.step(child, text)));
                format!("{}: {names}", self.count(index))
            }
            Shape::List => self.items(self.tree.children(Some(index)), node.count, text),
            _ => self.count(index),
        }
    }

    fn items(&self, items: impl Iterator<Item = usize>, count: usize, text: &str) -> String {
        let mut keys: Vec<String> = Vec::new();
        let mut labels: Vec<String> = Vec::new();
        for item in items.take(MAX_SAMPLED) {
            if self.node(item).shape != Shape::Map {
                continue;
            }
            for child in self.tree.children(Some(item)).take(MAX_SAMPLED) {
                let key = self.step(child, text);
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            labels.extend(self.label(item, text));
        }
        let mut described = format!("{count} item{}", if count == 1 { "" } else { "s" });
        if !keys.is_empty() {
            described += &format!(" with {}", shorten(keys.into_iter()).0);
        }
        if !labels.is_empty() {
            let is_all = labels.len() == count;
            let (names, more) = shorten(labels.into_iter());
            let rest = if is_all || more { "" } else { ", …" };
            described += &format!(": {names}{rest}");
        }
        described
    }

    pub fn find(&self, text: &str, name: &str) -> Vec<Symbol> {
        let query = Query::new(name);
        if query.path.is_empty() {
            return Vec::new();
        }
        let all = 0..self.tree.nodes.len();
        let ranked = all.filter_map(|index| Some((self.rank(index, &query, text)?, index)));
        let mut ranked: Vec<(usize, usize)> = ranked.collect();
        let best = ranked.iter().map(|(rank, _)| *rank).min();
        let is_value = |index: usize| self.node(index).shape == Shape::Value;
        let at_best = ranked.iter().filter(|(rank, _)| Some(*rank) == best);
        let at_best: Vec<usize> = at_best.map(|(_, index)| *index).collect();
        let is_told = matches!(at_best[..], [one] if !is_value(one));
        let is_open = best == Some(1) && !is_told;
        ranked.retain(|(rank, index)| {
            Some(*rank) == best || (is_open && *rank == 2 && !is_value(*index))
        });
        let mut found: Vec<usize> = ranked.into_iter().map(|(_, index)| index).collect();
        found.sort_by_key(|index| (is_value(*index), self.depth(*index)));
        let matches = found.into_iter().map(|index| {
            let node = self.node(index);
            let mut signature = match node.shape {
                Shape::Value => String::new(),
                _ => self.described(index, text),
            };
            if let Some(label) = self.label(index, text) {
                signature = format!("{} | {signature}", shown(&label));
            }
            Symbol {
                signature_range: node.range.clone(),
                ..self.symbol(index, node.range.clone(), signature, text)
            }
        });
        matches.collect()
    }

    fn rank(&self, index: usize, query: &Query, text: &str) -> Option<usize> {
        let key = self.key(index, text);
        if let Some(key) = &key {
            let key = normal(key).to_lowercase();
            let is_end = query
                .lower
                .ends_with(key.rsplit('/').next().unwrap_or_default());
            if !is_end {
                return None;
            }
        }
        let fits = |path, ignores_case| {
            let fit = self.fits(index, path, ignores_case, text)?;
            (fit.is_whole || !query.is_absolute).then_some(fit)
        };
        match fits(&query.path, false) {
            Some(fit) if fit.by_label => Some(2),
            Some(fit) => Some(usize::from(!fit.is_whole)),
            None => fits(&query.lower, true).map(|_| 3),
        }
    }

    fn fits(&self, index: usize, path: &str, ignores_case: bool, text: &str) -> Option<Fit> {
        let normal = |step: &str| {
            let step = normal(step);
            if ignores_case {
                step.to_lowercase()
            } else {
                step
            }
        };
        let mut rest = path;
        let mut current = Some(index);
        let mut by_label = false;
        let mut needs_dot = false;
        while !rest.is_empty() {
            let index = current.filter(|index| Some(*index) != self.root())?;
            if needs_dot {
                rest = rest.strip_suffix('.')?;
            }
            let step = normal(&self.step(index, text));
            if let Some(before) = rest.strip_suffix(step.as_str()) {
                rest = before;
                needs_dot = !self.node(index).key.is_empty();
            } else if !self.node(index).key.is_empty() {
                let mut ends = step.match_indices('/').map(|(at, _)| &step[at + 1..]);
                rest = ends.find_map(|end| {
                    let before = rest.strip_suffix(end).filter(|_| !end.is_empty())?;
                    (before.is_empty() || before.ends_with('.')).then_some(before)
                })?;
                by_label = true;
                needs_dot = true;
            } else {
                let label = normal(&self.label(index, text)?);
                let short = label.rsplit(' ').next().unwrap_or_default();
                let mut names = [label.as_str(), short].into_iter();
                rest = names.find_map(|name| rest.strip_suffix(name))?;
                by_label = true;
                needs_dot = true;
            }
            current = self.node(index).parent;
        }
        let is_whole = current.is_none_or(|index| Some(index) == self.root());
        Some(Fit { is_whole, by_label })
    }

    pub fn similar(&self, text: &str, name: &str, count: usize) -> Vec<String> {
        let query = Query::new(name);
        let last = query.path.rsplit(['.', '[']).next().unwrap_or_default();
        let mut steps: Vec<(String, usize)> = Vec::new();
        let mut known = std::collections::HashSet::new();
        for index in 0..self.tree.nodes.len() {
            if let Some(name) = self.key(index, text).or_else(|| self.label(index, text))
                && known.insert(name.clone())
            {
                steps.push((name, index));
            }
        }
        let names = steps.iter().map(|(name, _)| name.as_str());
        let closest = crate::similar::closest_names(last, names, count);
        let index_of = |name: &str| steps.iter().find(|(other, _)| other == name);
        let found = closest.into_iter().filter_map(index_of);
        found.map(|(_, index)| self.name(*index, text)).collect()
    }
}

#[derive(Debug, Clone, Copy)]
struct Fit {
    is_whole: bool,
    by_label: bool,
}

#[derive(Debug)]
struct Query {
    path: String,
    lower: String,
    is_absolute: bool,
}

impl Query {
    fn new(name: &str) -> Self {
        let mut path = name.trim().to_owned();
        for quote in ['"', '\''] {
            path = path.replace(&format!("[{quote}"), ".");
            path = path.replace(&format!("{quote}]"), "");
        }
        path = normal(&path).replace(".[", "[");
        let root = path.strip_prefix('$');
        let without_root = root
            .filter(|rest| rest.starts_with(['.', '[']))
            .unwrap_or(&path);
        let is_absolute = without_root.len() < path.len() || path.starts_with('.');
        let path = without_root.trim_start_matches('.').to_owned();
        Self {
            lower: path.to_lowercase(),
            path,
            is_absolute,
        }
    }
}

fn normal(step: &str) -> String {
    step.replace("::", ".").replace(['"', '\''], "")
}

fn shown(name: &str) -> String {
    let name = on_one_line(name);
    match name.trim() {
        "" => "\"\"".to_owned(),
        name => elide_middle(name, MAX_NAME).into_owned(),
    }
}

fn shorten(names: impl Iterator<Item = String>) -> (String, bool) {
    let mut line = String::new();
    for name in names {
        let name = shown(&name);
        if !line.is_empty() {
            if line.chars().count() + name.chars().count() > MAX_NAMES {
                return (line + ", …", true);
            }
            line += ", ";
        }
        line += &name;
    }
    (line, false)
}
