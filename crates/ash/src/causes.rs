use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::failures::{self, Failed, Runner};
use crate::focus::Whole;
use crate::fold::{self, plural};
use crate::voice::name;

const MAX_LINES: usize = 12;
const MAX_CHARS: usize = 400;
const MAX_BLOCK: usize = 5000;
const MAX_STATEMENT: usize = 30;

#[derive(Debug, Default)]
pub struct Cause {
    pub lines: Vec<usize>,
    texts: Vec<String>,
    block: (usize, usize),
}

pub struct Grouped {
    pub text: String,
    pub said: usize,
    pub covered: Vec<bool>,
    pub unsaid: Vec<bool>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static PLACE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\S.*\.\w+:\d+: \S"));
static SECTION: LazyLock<Regex> = LazyLock::new(|| regex(r"^=+ .+ =+$|^-+ Captured .+ -+$"));
static LISTED: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:FAILED|ERROR) .+? - (?P<why>\S.*)$"));
static THREAD: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^thread '.*'(?: \(\d+\))? (?P<rest>panicked at .*)$"));
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| regex(r"\b0x[0-9a-fA-F]+"));

pub fn is_of_pytest(line: &str) -> bool {
    line == "E" || line.starts_with("E ")
}

impl Cause {
    pub fn of(
        whole: &Whole,
        test: &Failed,
        names: &[usize],
        details: &[usize],
        starts: &HashSet<usize>,
    ) -> Self {
        let start = test.line - whole.first;
        let lines = &whole.lines;
        let own = |index: &usize| *index > start && !names.contains(index);
        let details: Vec<usize> = details.iter().copied().filter(own).collect();
        let mut cause = Self {
            block: (start, details.last().copied().unwrap_or(start)),
            ..Self::default()
        };
        if test.runner == Runner::Pytest {
            if test.has_details {
                let end = (start + 1..lines.len()).take(MAX_BLOCK).find(|index| {
                    let line = &lines[*index];
                    starts.contains(index)
                        || SECTION.is_match(line) && !line.starts_with('-')
                        || failures::is_named(line)
                });
                let end = end.unwrap_or(lines.len().min(start + MAX_BLOCK));
                cause.block.1 = end - 1;
                cause.lines = said_by_pytest(lines, start + 1, end);
            }
        } else if test.has_details {
            let is_error = |index: &usize| whole.errors[*index];
            let from = details.iter().position(is_error).unwrap_or(0);
            let of = details[from..].iter().copied();
            cause.lines = of.filter(|line| !lines[*line].trim().is_empty()).collect();
        }
        cause.lines.truncate(MAX_LINES);
        let shown = |line: &usize| {
            let line = &lines[*line];
            let text = THREAD.captures(line);
            let text = text.map_or(&line[..], |found| {
                found.name("rest").map_or("", |rest| rest.as_str())
            });
            fold::cut(text.trim_end(), MAX_CHARS)
        };
        cause.texts = cause.lines.iter().map(shown).collect();
        if cause.texts.is_empty() {
            let why =
                |line: &usize| Some((*line, LISTED.captures(&lines[*line])?["why"].to_owned()));
            if let Some((line, why)) = names.iter().find_map(why) {
                (cause.lines, cause.texts) = (vec![line], vec![why]);
            }
        }
        cause
    }

    pub fn source(&self, lines: &[String]) -> impl Iterator<Item = usize> {
        let captured = (self.block.0..=self.block.1)
            .find(|index| SECTION.is_match(&lines[*index]))
            .unwrap_or(self.block.1 + 1);
        let is_source =
            |index: &usize| !is_of_pytest(&lines[*index]) && !PLACE.is_match(&lines[*index]);
        (self.block.0 + 1..captured)
            .filter(is_source)
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn key(&self) -> String {
        ADDRESS
            .replace_all(&self.texts.join("\n"), "0xN")
            .into_owned()
    }

    fn chars(&self) -> usize {
        self.texts.iter().map(|text| text.chars().count() + 1).sum()
    }
}

fn said_by_pytest(lines: &[String], start: usize, end: usize) -> Vec<usize> {
    let is_said = |index: &usize| is_of_pytest(&lines[*index]);
    let Some(last) = (start..end).rfind(is_said) else {
        return Vec::new();
    };
    let first = (start..=last).rev().take_while(is_said).last();
    let first = first.unwrap_or(last);
    let says_more = |index: &usize| {
        let text = lines[*index][1..].trim();
        !text.is_empty() && text != "Use -v to get more diff"
    };
    let mut said: Vec<usize> = (first..=last)
        .filter(says_more)
        .take(MAX_LINES - 2)
        .collect();
    let mut before = (start..first).rev().take(MAX_STATEMENT);
    if let Some(statement) = before.find(|index| lines[*index].starts_with('>')) {
        said.insert(0, statement);
    }
    let place = (last + 1..end)
        .take(3)
        .find(|index| PLACE.is_match(&lines[*index]));
    said.extend(place);
    said
}

struct Group<'a> {
    tests: Vec<usize>,
    cause: &'a Cause,
    is_said: bool,
}

pub fn grouped(whole: &Whole, failed: &[Failed], causes: &[Cause], max: usize) -> Option<Grouped> {
    let mut covered = whole.told.clone();
    for cause in causes {
        covered[cause.block.0..=cause.block.1].fill(true);
        cause.lines.iter().for_each(|line| covered[*line] = true);
    }
    let has_others = (0..covered.len()).any(|line| whole.errors[line] && !covered[line]);
    let others = if has_others { max / 8 } else { max / 20 };
    let row = |test: &Failed| format!("  {}: {}\n", test.line, test.name);
    let mut groups: Vec<Group> = Vec::new();
    let mut known: HashMap<String, usize> = HashMap::new();
    for (index, cause) in causes.iter().enumerate() {
        let at = *known.entry(cause.key()).or_insert(groups.len());
        if at == groups.len() {
            groups.push(Group {
                tests: Vec::new(),
                cause,
                is_said: false,
            });
        }
        groups[at].tests.push(index);
    }
    let ash = name();
    let has_same = groups.iter().any(|group| group.tests.len() > 1);
    let count = plural(failed.len(), "failed test");
    let same = match has_same {
        true => "; those with the same reason stand together above it",
        false => "",
    };
    let head = format!("[{ash}: {count}, each with the number of its line in the log{same}]\n");
    let unsaid = format!("[{ash}: no reason is shown for these]\n");
    let chars = |text: &str| text.chars().count();
    let names: usize = failed.iter().map(|test| chars(&row(test))).sum();
    let used = chars(&head) + names + chars(&unsaid);
    let mut left = (max - others).checked_sub(used)?;
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by_key(|at| std::cmp::Reverse(groups[*at].tests.len()));
    for at in order {
        let cost = groups[at].cause.chars();
        if cost > 0 && cost <= left {
            left -= cost;
            groups[at].is_said = true;
        }
    }
    let mut out = Grouped {
        text: head,
        said: 0,
        covered,
        unsaid: vec![false; whole.lines.len()],
    };
    for group in groups.iter().filter(|group| group.is_said) {
        group
            .tests
            .iter()
            .for_each(|test| out.text += &row(&failed[*test]));
        for text in &group.cause.texts {
            out.text += text;
            out.text.push('\n');
        }
        out.said += group.tests.len();
    }
    let rest = groups.iter().filter(|group| !group.is_said);
    let mut rest: Vec<usize> = rest.flat_map(|group| group.tests.iter().copied()).collect();
    rest.sort_unstable();
    if !rest.is_empty() && out.said > 0 {
        out.text += &unsaid;
    }
    for test in &rest {
        out.text += &row(&failed[*test]);
        causes[*test]
            .lines
            .iter()
            .for_each(|line| out.unsaid[*line] = true);
    }
    for cause in causes {
        out.covered[cause.block.0..=cause.block.1].fill(true);
        cause
            .lines
            .iter()
            .for_each(|line| out.covered[*line] = true);
    }
    Some(out)
}

pub fn is_heading(line: &str) -> bool {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"^(?:=+ (?:short test summary info|FAILURES|ERRORS) =+|failures:|Failed tests:)$")
    });
    HEADING.is_match(line)
}
