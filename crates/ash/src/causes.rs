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
const LONG_VALUE: usize = 40;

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
    pub cut: usize,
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

fn is_empty(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with("note: run with `RUST_BACKTRACE=1`")
}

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
            cause.lines = of.filter(|line| !is_empty(&lines[*line])).collect();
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

    fn told(&self, depth: Depth) -> Vec<&str> {
        let texts = || self.texts.iter().map(String::as_str);
        let said: Vec<&str> = texts().filter(|text| is_of_pytest(text)).collect();
        let place = self.texts.last().filter(|text| !is_of_pytest(text));
        let place = place.map(String::as_str);
        match depth {
            Depth::Whole => texts().collect(),
            Depth::Start if said.is_empty() => texts().take(4).collect(),
            Depth::Least if said.is_empty() => texts().take(2).collect(),
            Depth::Start => said.into_iter().take(2).chain(place).collect(),
            Depth::Least => said.into_iter().take(1).chain(place).collect(),
        }
    }

    fn chars(&self, depth: Depth) -> usize {
        let texts = self.told(depth);
        texts.iter().map(|text| text.chars().count() + 1).sum()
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
    let mut said: Vec<usize> = Vec::new();
    for line in (first..=last).filter(says_more) {
        let again = lines[line].split_once("where ").map(|(_, value)| value);
        let again = again.and_then(|value| Some(value.rsplit_once(" = ")?.0));
        let again = again.filter(|value| value.len() >= LONG_VALUE);
        let is_again =
            again.is_some_and(|value| said.iter().any(|before| lines[*before].contains(value)));
        if !is_again {
            said.push(line);
        }
    }
    said.truncate(MAX_LINES - 2);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Depth {
    Whole,
    Start,
    Least,
}

struct Group<'a> {
    tests: Vec<usize>,
    cause: &'a Cause,
    said: Option<Depth>,
}

fn say(groups: &mut [Group], room: usize) {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.retain(|at| groups[*at].cause.chars(Depth::Least) > 0);
    order.sort_by_key(|at| std::cmp::Reverse(groups[*at].tests.len()));
    let all = |depth: Depth| -> usize {
        let chars = order.iter().map(|at| groups[*at].cause.chars(depth));
        chars.sum()
    };
    if all(Depth::Whole) <= room {
        order
            .iter()
            .for_each(|at| groups[*at].said = Some(Depth::Whole));
        return;
    }
    let mut left = room;
    let first = order.first().copied();
    let first_whole = first.map(|at| (at, Depth::Whole));
    let least = order.iter().map(|at| (*at, Depth::Least));
    let more = order.iter().map(|at| (*at, Depth::Start));
    let steps: Vec<(usize, Depth)> = match all(Depth::Least) <= room {
        true => least.chain(first_whole).chain(more).collect(),
        false => first_whole.into_iter().chain(least).collect(),
    };
    for (at, depth) in steps {
        let group = &mut groups[at];
        let before = group.said.map_or(0, |depth| group.cause.chars(depth));
        let chars = group.cause.chars(depth);
        if chars > before && chars - before <= left {
            left -= chars - before;
            group.said = Some(depth);
        }
    }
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
                said: None,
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
    let head = |cut: &str| {
        format!("[{ash}: {count}, each with the number of its line in the log{cut}{same}]\n")
    };
    let are_cut = "; long reasons are cut";
    let unsaid = format!("[{ash}: no reason is shown for these]\n");
    let chars = |text: &str| text.chars().count();
    let names: usize = failed.iter().map(|test| chars(&row(test))).sum();
    let used = chars(&head(are_cut)) + names + chars(&unsaid);
    say(&mut groups, (max - others).checked_sub(used)?);
    let cut_of = |group: &Group| -> usize {
        let Some(depth) = group.said else {
            return 0;
        };
        let texts = group.cause.told(depth);
        let lines = group.cause.lines.iter().zip(&group.cause.texts);
        let is_cut = |(line, text): &(&usize, &String)| {
            whole.errors[**line] && !texts.contains(&text.as_str())
        };
        lines.filter(is_cut).count() * group.tests.len()
    };
    let is_cut = |group: &Group| group.said.is_some_and(|depth| depth != Depth::Whole);
    let mut out = Grouped {
        text: head(match groups.iter().any(is_cut) {
            true => are_cut,
            false => "",
        }),
        cut: groups.iter().map(cut_of).sum(),
        said: 0,
        covered,
        unsaid: vec![false; whole.lines.len()],
    };
    for group in &groups {
        let Some(depth) = group.said else {
            continue;
        };
        group
            .tests
            .iter()
            .for_each(|test| out.text += &row(&failed[*test]));
        for text in group.cause.told(depth) {
            out.text += text;
            out.text.push('\n');
        }
        out.said += group.tests.len();
    }
    let rest = groups.iter().filter(|group| group.said.is_none());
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
