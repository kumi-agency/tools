use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::patch::{FilePatch, Op, Row};

const MIN_LINES: usize = 3;
const VALUES: [&str; 12] = [
    "true",
    "false",
    "True",
    "False",
    "null",
    "None",
    "nil",
    "undefined",
    "yes",
    "no",
    "on",
    "off",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rename {
    pub old: String,
    pub new: String,
    pub lines: usize,
    pub files: Vec<(String, usize)>,
}

#[derive(Debug, Default)]
pub struct Folded {
    pub renames: Vec<Rename>,
    pub rows: Vec<HashSet<usize>>,
}

type Pair<'a> = (&'a str, &'a str);

fn tokens(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let end = match is_word(first) {
            true => rest.find(|c| !is_word(c)).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        let (token, after) = rest.split_at(end);
        rest = after;
        Some(token)
    })
}

fn is_name(token: &str) -> bool {
    token.starts_with(|c: char| c.is_alphabetic() || c == '_') && !VALUES.contains(&token)
}

fn only_rename<'a>(old: &'a str, new: &'a str) -> Option<Pair<'a>> {
    let (mut olds, mut news) = (tokens(old), tokens(new));
    let mut pair = None;
    loop {
        match (olds.next(), news.next()) {
            (None, None) => return pair,
            (Some(old), Some(new)) if old == new => {}
            (Some(old), Some(new)) if is_name(old) && is_name(new) => {
                if *pair.get_or_insert((old, new)) != (old, new) {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

struct Block {
    removed: Vec<usize>,
    added: Vec<usize>,
}

fn blocks(rows: &[Row]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut is_open = false;
    for (index, row) in rows.iter().enumerate() {
        if row.op == Op::Context {
            is_open = false;
            continue;
        }
        if !is_open || row.starts_hunk {
            blocks.push(Block {
                removed: Vec::new(),
                added: Vec::new(),
            });
        }
        is_open = true;
        let block = blocks.last_mut().expect("one was opened");
        match row.op {
            Op::Removed => block.removed.push(index),
            _ => block.added.push(index),
        }
    }
    blocks.retain(|block| !block.removed.is_empty() && !block.added.is_empty());
    blocks
}

fn matching<'a>(patch: &'a FilePatch, block: &Block) -> Vec<(Pair<'a>, usize, usize)> {
    let line = |index: usize| patch.raw_line(&patch.rows[index]);
    let mut found = Vec::new();
    let mut next = 0;
    for old in &block.removed {
        let later = block.added[next..].iter().enumerate();
        let mut pairs = later.filter_map(|(at, new)| {
            let is_same_end = patch.rows[*old].is_unterminated == patch.rows[*new].is_unterminated;
            let pair = only_rename(line(*old), line(*new)).filter(|_| is_same_end)?;
            Some((at, pair, *new))
        });
        if let Some((at, pair, new)) = pairs.next() {
            found.push((pair, *old, new));
            next += at + 1;
        }
    }
    found
}

fn words(text: &str) -> HashSet<&str> {
    tokens(text).filter(|token| is_name(token)).collect()
}

pub fn fold(patches: &[(String, Option<&FilePatch>)]) -> Folded {
    let mut lines: Vec<Vec<(Pair, usize, usize)>> = Vec::new();
    let mut totals: HashMap<Pair, usize> = HashMap::new();
    for (_, patch) in patches {
        let Some(patch) = patch.filter(|patch| !patch.is_binary && !patch.is_new) else {
            lines.push(Vec::new());
            continue;
        };
        let mut found: Vec<_> = blocks(&patch.rows)
            .iter()
            .flat_map(|block| matching(patch, block))
            .collect();
        if !found.is_empty() {
            let (before, after) = (words(&patch.old.text), words(&patch.new.text));
            found.retain(|((old, new), ..)| !after.contains(old) && !before.contains(new));
        }
        for (pair, ..) in &found {
            *totals.entry(*pair).or_default() += 1;
        }
        lines.push(found);
    }
    let mut folded = Folded::default();
    for ((path, _), found) in patches.iter().zip(&lines) {
        let mut rows = HashSet::new();
        for (pair, old, new) in found {
            if totals[pair] < MIN_LINES {
                continue;
            }
            rows.extend([*old, *new]);
            let is_it = |rename: &Rename| (&*rename.old, &*rename.new) == *pair;
            let rename = match folded.renames.iter().position(is_it) {
                Some(index) => &mut folded.renames[index],
                None => {
                    folded.renames.push(Rename {
                        old: pair.0.to_owned(),
                        new: pair.1.to_owned(),
                        lines: 0,
                        files: Vec::new(),
                    });
                    folded.renames.last_mut().expect("it was pushed")
                }
            };
            rename.lines += 1;
            match rename.files.last_mut() {
                Some((last, count)) if last == path => *count += 1,
                _ => rename.files.push((path.clone(), 1)),
            }
        }
        folded.rows.push(rows);
    }
    folded
        .renames
        .sort_by_key(|rename| std::cmp::Reverse(rename.lines));
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_with_nothing_but_a_rename() {
        for (old, new, expected) in [
            ("a(old, old)", "a(new, new)", Some(("old", "new"))),
            ("import old", "import new", Some(("old", "new"))),
            ("a(old, old)", "a(new, old)", Some(("old", "new"))),
            ("a(old, b)", "a(new, c)", None),
            ("a(old)", "a(new) ", None),
            ("x = 1", "x = 2", None),
            ("x = true", "x = false", None),
            ("same", "same", None),
        ] {
            assert_eq!(only_rename(old, new), expected, "{old} | {new}");
        }
    }
}
