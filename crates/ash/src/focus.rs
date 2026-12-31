use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use ard::digest::recognise::{actions_time, is_next_test, is_record};
use regex::Regex;

use crate::causes::{self, Cause, Grouped};
use crate::condense::{Item, condense};
use crate::failures::{self, Failed, Finder, Runner};
use crate::fold::{self, Body, Chosen, MARK, MAX_LINE_CHARS, SUCCESS_LINES, plural};
use crate::passing::{Tally, is_head_of_warning, is_noise};
use crate::results::{Shown as Reasons, Text as Reason};
use crate::summary;
use crate::voice::name;

const LAST_LINES: usize = 10;
const LINES_BEFORE: usize = 5;
const LINES_AFTER: usize = 40;
const MANY: usize = 4;
const OWN_LINES: usize = 5;
const PROGRESS: usize = 10;
const AFTER: usize = 12;
const AFTER_IN_RECORDS: usize = 2;
const AFTER_AT_SAME_LEVEL: usize = 5;
const LONG: usize = 1 << 20;
const TRIES: usize = 8;

pub struct Whole {
    pub first: usize,
    pub lines: Vec<String>,
    pub errors: Vec<bool>,
    pub told: Vec<bool>,
    pub unsaid: Vec<bool>,
    pub titles: HashMap<usize, String>,
}

const DETAILS: usize = 40;

static LIBRARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*at (?:.*[( /])?(?:node:|.*node_modules/|(?:java\.base|java\.logging)/|jdk\.internal\.|java\.lang\.reflect\.",
        r"|sun\.reflect\.|org\.junit\.|junit\.framework\.|org\.gradle\.|org\.apache\.maven\.|worker\.org\.gradle\.",
        r"|org\.testng\.|kotlin\.reflect\.)",
    ))
    .expect("the pattern is valid")
});
static FRAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*at \S").expect("the pattern is valid"));

const ERROR: &str = "error: ";
const WIDTHS: [usize; 5] = [usize::MAX, 4000, 2000, 1000, 600];
static CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[>→]\s*)?\d+ ?[|│]").expect("the pattern is valid"));

#[derive(Clone)]
struct Row {
    first: usize,
    last: usize,
    text: String,
    is_cut: bool,
    item: usize,
}

struct Candidate {
    rows: Vec<Row>,
    matters: Vec<bool>,
}

impl Whole {
    fn number(&self, index: usize) -> usize {
        self.first + index
    }

    fn total_errors(&self) -> usize {
        self.errors.iter().filter(|is_error| **is_error).count()
    }

    pub fn of_success(mut self, max: usize) -> Body {
        let mut items = condense(&self.lines);
        let all = |items: &[Item], tally: Option<&str>| {
            let body = self.lay_out(items, &self.rows(items, max), &Reasons::default(), tally);
            (length(&body.text) <= max).then_some(body)
        };
        let whole = all(&items, None);
        let tally = Tally::take(&self.lines, &mut items);
        if let Some(tally) = tally.as_ref().filter(|tally| tally.is_counted) {
            let text = tally.text(self.first);
            if let Some(body) = self.of_tests(&items, max, &text) {
                return body;
            }
        }
        let tally = tally.map(|tally| tally.text(self.first));
        let all = |items: &[Item], tally: Option<&str>| {
            let body = self.lay_out(items, &self.rows(items, max), &Reasons::default(), tally);
            (length(&body.text) <= max).then_some(body)
        };
        let body = match &tally {
            Some(_) => whole.and_then(|_| all(&items, tally.as_deref())),
            None => whole,
        };
        body.unwrap_or_else(|| self.lay_out_ends(&items, max, 0, SUCCESS_LINES, tally.as_deref()))
    }

    fn of_tests(&mut self, items: &[Item], max: usize, tally: &str) -> Option<Body> {
        let room = max.checked_sub(length(tally) + 2 * MARK)?;
        let rows = self.rows(items, MAX_LINE_CHARS.min(room));
        let (warnings, others): (Vec<Row>, Vec<Row>) =
            rows.into_iter().partition(|row| items[row.item].is_warning);
        let cost = |row: &Row| {
            let alike = items[row.item].alike.as_ref();
            length(&row.text) + alike.map_or(0, |alike| length(&alike.mark) + 1)
        };
        let is_short = warnings.iter().map(cost).sum::<usize>() <= fold::SHORT.min(room / 2);
        let mut left = room;
        let mut missing = 0;
        let mut chosen: Vec<Row> = Vec::new();
        for row in warnings {
            let is_head = is_head_of_warning(&self.lines[row.first]);
            if (is_short || is_head) && cost(&row) <= left * 3 / 4 {
                left -= cost(&row);
                chosen.push(row);
            } else {
                missing += usize::from(is_head);
                self.told[row.first..=row.last].fill(true);
            }
        }
        let shape = |row: &Row| -> String {
            let text = row.text.chars();
            text.filter(|c| !c.is_ascii_digit()).collect()
        };
        let mut shapes: HashMap<String, usize> = HashMap::new();
        for row in &others {
            *shapes.entry(shape(row)).or_default() += 1;
        }
        let is_own = |row: &Row| !row.text.trim().is_empty() && shapes[&shape(row)] < PROGRESS;
        for row in others.into_iter().filter(is_own).rev().take(OWN_LINES) {
            if cost(&row) > left {
                break;
            }
            left -= cost(&row);
            chosen.push(row);
        }
        chosen.sort_by_key(|row| row.first);
        let more = match missing {
            0 => String::new(),
            _ => format!(
                "[{}: {} about warnings]\n",
                name(),
                plural(missing, "more line")
            ),
        };
        let body = self.lay_out(items, &chosen, &Reasons::default(), Some(&(more + tally)));
        (length(&body.text) <= max).then_some(body)
    }

    fn lay_out_ends(
        &self,
        items: &[Item],
        max: usize,
        head: usize,
        max_tail: usize,
        tally: Option<&str>,
    ) -> Body {
        let mut room = max.saturating_sub(tally.map_or(0, length));
        for _ in 0..TRIES {
            let ends = self.ends(items, room, head, max_tail);
            let body = self.lay_out(items, &ends, &Reasons::default(), tally);
            let chars = length(&body.text);
            if chars <= max {
                return body;
            }
            room = room.saturating_sub(chars - max);
        }
        let mut body = self.lay_out(items, &[], &Reasons::default(), None);
        body.text.clear();
        body
    }

    pub fn of_failure(mut self, max: usize, reasons: &Reasons) -> Body {
        let items = condense(&self.lines);
        let mut finder = Finder::default();
        for (index, line) in self.lines.iter().enumerate() {
            finder.take(self.number(index), line);
        }
        let (failed, named) = finder.finish_with_lines();
        let causes = self.name_once(&failed, &named);
        let is_clear = self.says_why(&items) || !failed.is_empty();
        if self.total_errors() == 0 && !is_clear {
            let head = max.saturating_sub(MARK) / 5;
            return self.lay_out_ends(&items, max, head, usize::MAX, None);
        }
        let (usual, said) = self.usual(&items, &failed, &causes, is_clear, max, reasons);
        if failed.is_empty() || reasons.count() > 0 {
            return usual;
        }
        let Some(grouped) = causes::grouped(&self, &failed, &causes, max) else {
            return usual;
        };
        let most = grouped.said;
        let is_of_pytest = |test: &Failed| test.runner == Runner::Pytest;
        let is_usual = failed.len() < MANY || !failed.iter().all(is_of_pytest);
        if most < said || most == said && is_usual {
            return usual;
        }
        match self.with_causes(&items, grouped, failed.len(), max) {
            Some(body) if most > said || length(&body.text) < length(&usual.text) => body,
            _ => usual,
        }
    }

    fn name_once(&mut self, failed: &[Failed], named: &HashMap<usize, usize>) -> Vec<Cause> {
        let mut names: Vec<Vec<usize>> = vec![Vec::new(); failed.len()];
        for (line, test) in named {
            names[*test].push(line - self.first);
        }
        names.iter_mut().for_each(|lines| lines.sort_unstable());
        let starts: HashSet<usize> = failed.iter().map(|test| test.line - self.first).collect();
        let mut causes = Vec::new();
        for (test, names) in failed.iter().zip(&names) {
            let details = self.details(test, &starts);
            let cause = Cause::of(self, test, names, &details, &starts);
            if test.runner == Runner::Pytest && !cause.lines.is_empty() && test.has_details {
                for line in cause.source(&self.lines) {
                    self.errors[line] = false;
                }
                if test.name.contains(".py") {
                    let title = format!("____ {} ____", test.name);
                    self.titles.insert(test.line - self.first, title);
                }
            }
            causes.push(cause);
        }
        for line in names.into_iter().flatten() {
            self.told[line] = !starts.contains(&line);
        }
        for (test, cause) in failed.iter().zip(&causes) {
            if !test.has_details {
                cause.lines.iter().for_each(|line| self.told[*line] = false);
            }
        }
        let mut is_before_told = false;
        for (index, line) in self.lines.iter().enumerate().rev() {
            if self.told[index] {
                is_before_told = true;
            } else if !line.trim().is_empty() {
                self.told[index] = is_before_told && causes::is_heading(line);
                is_before_told = false;
            }
        }
        causes
    }

    fn with_causes(
        &mut self,
        items: &[Item],
        grouped: Grouped,
        failed: usize,
        max: usize,
    ) -> Option<Body> {
        let left = max.checked_sub(length(&grouped.text))?;
        (self.told, self.unsaid) = (grouped.covered, grouped.unsaid);
        for item in items {
            let line = &self.lines[item.first];
            if item.is_about_passed
                || !self.errors[item.first] && is_noise(line)
                || causes::is_heading(line)
            {
                self.told[item.first..=item.last].fill(true);
            }
        }
        for backwards in [false, true] {
            let mut is_beside = true;
            let mut tell = |line: usize| match self.lines[line].trim().is_empty() {
                true => self.told[line] |= is_beside,
                false => is_beside = self.told[line],
            };
            match backwards {
                false => (0..self.lines.len()).for_each(&mut tell),
                true => (0..self.lines.len()).rev().for_each(&mut tell),
            }
        }
        let text = self.text_of(items);
        let has_errors = (0..self.lines.len()).any(|line| self.errors[line] && !self.told[line]);
        let end = self.lines.len().saturating_sub(3 * LAST_LINES);
        let mut room = left;
        for _ in 0..TRIES {
            let rows = match has_errors {
                true => self.relevant(self.candidate(items, &text, room)?, &[], end),
                false => {
                    let ends = self.ends(items, room, 0, LAST_LINES).into_iter();
                    ends.filter(|row| row.last >= end).collect()
                }
            };
            let mut body = self.lay_out(items, &rows, &Reasons::default(), None);
            let chars = length(&body.text);
            if chars <= left {
                body.text = grouped.text + &body.text;
                body.error_lines_shown = body.error_lines_shown.saturating_sub(grouped.cut);
                body.failed_tests = failed;
                return Some(body);
            }
            room = (room * left / chars).min(room * 9 / 10);
        }
        None
    }

    fn text_of(&self, items: &[Item]) -> String {
        items.iter().fold(String::new(), |mut text, item| {
            if self.is_only_known_here(item) {
                text += ERROR;
            }
            text += match self.is_out(item) {
                false => &self.lines[item.first],
                true => "",
            };
            text.push('\n');
            text
        })
    }

    fn is_out(&self, item: &Item) -> bool {
        item.is_about_passed || self.told[item.first]
    }

    fn usual(
        &self,
        items: &[Item],
        failed: &[Failed],
        causes: &[Cause],
        is_clear: bool,
        max: usize,
        reasons: &Reasons,
    ) -> (Body, usize) {
        let text = self.text_of(items);
        let said = |rows: &[Row]| {
            let shown = rows.iter().flat_map(|row| row.first..=row.last);
            let shown: HashSet<usize> = shown.collect();
            let is_said = |cause: &&Cause| {
                !cause.lines.is_empty() && cause.lines.iter().all(|line| shown.contains(line))
            };
            causes.iter().filter(is_said).count()
        };
        let names = list(failed, &HashSet::new(), &Reasons::default(), usize::MAX);
        let all_names = length(&names.text);
        let for_names = match all_names <= max {
            true => max,
            false => max * 3 / 4,
        };
        let room = max.saturating_sub(all_names + LAST_LINES * 100);
        let reasons = &reasons.fit(room.clamp(max / 8, max / 2));
        let mut room = match is_clear {
            true if text.len() < LONG => max * 4,
            true => max * 3 / 2,
            false => max,
        };
        for _ in 0..TRIES {
            let Some(candidate) = self.candidate(items, &text, room) else {
                break;
            };
            let taken: usize = candidate.rows.iter().map(|row| length(&row.text)).sum();
            let mut rows = match is_clear {
                true => self.relevant(candidate, failed, 0),
                false => candidate.rows,
            };
            let build = |rows: &[Row]| {
                let body = self.lay_out(items, rows, reasons, None);
                let shown = rows.iter().flat_map(|row| row.first..=row.last);
                let shown: HashSet<usize> = shown.map(|index| self.number(index)).collect();
                let is_missing = |failed: &&Failed| {
                    let lines = failed.line..=failed.line + self.lines_of_name(failed);
                    lines.into_iter().any(|line| !shown.contains(&line))
                };
                let missing: Vec<Failed> = failed.iter().filter(is_missing).cloned().collect();
                let names = list(&missing, &shown, reasons, for_names);
                let chars = length(&names.text) + length(&body.text);
                (body, names, chars)
            };
            let mut built = build(&rows);
            let chars = built.2;
            if chars <= max {
                if text.len() < LONG {
                    built = self.fill(items, &mut rows, failed, built, max, build);
                }
                let (mut body, names, _) = built;
                names.add_to(&mut body);
                body.failed_tests = failed.len();
                return (body, said(&rows));
            }
            let used = room.min(taken);
            let less = (used * max / chars).min(used.saturating_sub(chars - max));
            room = less.min(used * 19 / 20);
        }
        let names = list(failed, &HashSet::new(), reasons, max);
        let left = max - length(&names.text);
        let mut body = self.lay_out_ends(items, left, 0, LAST_LINES, None);
        names.add_to(&mut body);
        body.failed_tests = failed.len();
        (body, 0)
    }

    fn is_only_known_here(&self, item: &Item) -> bool {
        self.errors[item.first]
            && !item.is_about_passed
            && !fold::is_known_to_ard(&self.lines[item.first])
    }

    fn lines_of_name(&self, failed: &Failed) -> usize {
        let line = &self.lines[failed.line - self.first];
        let levels = failed.name.matches(" > ").count();
        match failed.runner {
            Runner::Numbered if line.ends_with(" Failure:") || line.ends_with(" Error:") => 1,
            Runner::Numbered if !line.contains(" > ") => levels,
            _ => 0,
        }
    }

    fn fill(
        &self,
        items: &[Item],
        rows: &mut Vec<Row>,
        failed: &[Failed],
        built: (Body, Names, usize),
        max: usize,
        build: impl Fn(&[Row]) -> (Body, Names, usize),
    ) -> (Body, Names, usize) {
        let mut taken: HashSet<usize> = rows.iter().flat_map(|row| row.first..=row.last).collect();
        let starts: HashSet<usize> = failed.iter().map(|test| test.line - self.first).collect();
        let mut details: HashSet<usize> = HashSet::new();
        let mut blocks: Vec<Vec<Row>> = Vec::new();
        for test in failed {
            let lines = self.details(test, &starts);
            details.extend(&lines);
            let more = lines.into_iter().filter(|line| taken.insert(*line));
            let more = more.filter_map(|line| {
                let item = items.binary_search_by_key(&line, |item| item.first).ok()?;
                (!self.is_out(&items[item])).then(|| self.row(item, &items[item], MAX_LINE_CHARS))
            });
            let more: Vec<Row> = more.collect();
            if !more.is_empty() {
                blocks.push(more);
            }
        }
        let with = |count: usize| {
            let more = blocks[..count].iter().flatten().cloned();
            let mut all: Vec<Row> = rows.iter().cloned().chain(more).collect();
            all.sort_by_key(|row| row.first);
            all
        };
        let (mut best, mut chosen) = (built, rows.clone());
        let (mut low, mut high) = (0, blocks.len());
        while low < high {
            let middle = (low + high).div_ceil(2);
            let all = with(middle);
            let next = build(&all);
            if next.2 <= max {
                (best, chosen, low) = (next, all, middle);
            } else {
                high = middle - 1;
            }
        }
        let is_cut = |row: &Row| {
            row.is_cut
                && row.first == row.last
                && (self.errors[row.first] || details.contains(&row.first))
                && !CODE.is_match(&self.lines[row.first])
        };
        if !chosen.iter().any(is_cut) {
            *rows = chosen;
            return best;
        }
        for width in WIDTHS {
            let widened = chosen.iter().map(|row| match is_cut(row) {
                true => self.row(row.item, &items[row.item], width),
                false => row.clone(),
            });
            let widened: Vec<Row> = widened.collect();
            let next = build(&widened);
            if next.2 <= max {
                (best, chosen) = (next, widened);
                break;
            }
        }
        let cut = chosen.iter().find(|row| is_cut(row));
        best.0.cut_error = cut.map(|row| self.number(row.first));
        *rows = chosen;
        best
    }

    fn details(&self, test: &Failed, starts: &HashSet<usize>) -> Vec<usize> {
        static BORDER: LazyLock<Regex> = LazyLock::new(|| {
            let pattern = r"^\((?:pass|fail|skip|todo)\) |^\s+Start +\d+: |^\S+\.\w+:$";
            Regex::new(pattern).expect("the pattern is valid")
        });
        let start = test.line - self.first;
        let line = |index: &usize| &self.lines[*index];
        let is_border = |index: &usize| {
            let line = line(index);
            starts.contains(index)
                || BORDER.is_match(line)
                || is_next_test(line)
                || failures::is_named(line)
                || summary::of(line).is_some() && !line.trim().is_empty()
        };
        let mut lines: Vec<usize> = match test.runner {
            Runner::GoJson => {
                let of_test = format!("\"Test\":\"{}\",\"Output\":\"", test.name);
                let is_own = |index: &usize| {
                    line(index).contains(&of_test)
                        && !["=== ", "--- "]
                            .iter()
                            .any(|start| line(index).contains(&format!("\"Output\":\"{start}")))
                };
                (start.saturating_sub(LAST_LINES * DETAILS)..start)
                    .rev()
                    .filter(is_own)
                    .take(DETAILS)
                    .collect()
            }
            Runner::Bun => {
                let before = (0..start).rev().take(DETAILS);
                before.take_while(|index| !is_border(index)).collect()
            }
            runner => {
                let is_sure = test.has_details || runner == Runner::Ctest;
                let of_name = start + self.lines_of_name(test);
                let after = (start + 1..self.lines.len()).take(DETAILS);
                after
                    .take_while(|index| {
                        *index <= of_name
                            || !is_border(index)
                                && (is_sure
                                    || line(index).is_empty()
                                    || line(index).starts_with([' ', '\t']))
                    })
                    .collect()
            }
        };
        lines.push(start);
        lines.sort_unstable();
        while lines.pop_if(|last| line(last).trim().is_empty()).is_some() {}
        let is_library = |index: &usize| LIBRARY.is_match(line(index));
        lines.retain(|index| !is_library(index));
        lines
    }

    fn says_why(&self, items: &[Item]) -> bool {
        let is_clear = |(line, is_error): (&String, &bool)| *is_error && !says_nothing(line);
        self.lines.iter().zip(&self.errors).any(is_clear)
            || items.iter().any(|item| item.is_finding)
    }

    fn rows(&self, items: &[Item], width: usize) -> Vec<Row> {
        let lines = items.iter().enumerate();
        let lines = lines.filter(|(_, item)| !self.is_out(item));
        lines.map(|(item, of)| self.row(item, of, width)).collect()
    }

    fn row(&self, item: usize, of: &Item, width: usize) -> Row {
        let title = self.titles.get(&of.first).filter(|_| of.first == of.last);
        let text = title.unwrap_or(&self.lines[of.first]);
        let shown = fold::cut(text, width);
        Row {
            first: of.first,
            last: of.last,
            is_cut: shown.len() != text.len(),
            text: shown + "\n",
            item,
        }
    }

    fn ends(&self, items: &[Item], max: usize, head: usize, max_tail: usize) -> Vec<Row> {
        let marks = if self.first > 1 { 2 * MARK } else { MARK };
        let room = max.saturating_sub(marks);
        let width = MAX_LINE_CHARS.min(room.saturating_sub(MARK) / 2);
        let cost = |row: &Row| {
            let alike = items[row.item].alike.as_ref();
            length(&row.text) + alike.map_or(0, |alike| length(&alike.mark) + 1)
        };
        let lines = items.iter().enumerate();
        let mut lines = lines.filter(|(_, item)| !self.is_out(item));
        let (mut start, mut end, mut used) = (Vec::new(), Vec::new(), 0);
        let mut next = lines.next().map(|(item, of)| self.row(item, of, width));
        while let Some(row) = next.take_if(|row| used + cost(row) <= head) {
            used += cost(&row);
            start.push(row);
            next = lines.next().map(|(item, of)| self.row(item, of, width));
        }
        let rest = lines.rev().map(|(item, of)| self.row(item, of, width));
        for row in rest.chain(next).take(max_tail) {
            if used + cost(&row) > room {
                break;
            }
            used += cost(&row);
            end.push(row);
        }
        start.extend(end.into_iter().rev());
        start
    }

    fn candidate(&self, items: &[Item], text: &str, room: usize) -> Option<Candidate> {
        let Chosen { lines, .. } = fold::choose(text.as_bytes(), room)?;
        let mut candidate = Candidate {
            rows: Vec::new(),
            matters: Vec::new(),
        };
        for line in lines {
            let (first, last) = (line.n - 1, line.n + line.count - 2);
            let is_together = items[last].last - items[first].first == last - first;
            let mut add = |first: usize, last: usize, text: String| {
                if self.is_out(&items[first]) {
                    return;
                }
                let is_error = self.errors[items[first].first];
                let (text, is_cut) = match self.is_only_known_here(&items[first]) {
                    true if first == last => {
                        let row = self.row(first, &items[first], MAX_LINE_CHARS);
                        (row.text, row.is_cut)
                    }
                    false if first == last && self.titles.contains_key(&items[first].first) => {
                        let row = self.row(first, &items[first], MAX_LINE_CHARS);
                        (row.text, row.is_cut)
                    }
                    true => (text.replacen(ERROR, "", 1), line.is_cut()),
                    false => (text, line.is_cut()),
                };
                candidate.matters.push(is_error || items[first].is_finding);
                candidate.rows.push(Row {
                    first: items[first].first,
                    last: items[last].last,
                    text,
                    is_cut,
                    item: last,
                });
            };
            let shown = line.shown();
            let has_mark = (first..last).any(|item| items[item].alike.is_some());
            let more = line.count - 1;
            let note = format!(
                "[{}: line {} repeated {more} more times]\n",
                name(),
                self.number(items[first].first)
            );
            if more > 0 && is_together && !has_mark && note.len() < more * shown.len() {
                add(first, last, shown + &note);
            } else {
                (first..=last).for_each(|item| add(item, item, shown.clone()));
            }
        }
        Some(candidate)
    }

    fn relevant(
        &self,
        Candidate { rows, matters }: Candidate,
        failed: &[Failed],
        from: usize,
    ) -> Vec<Row> {
        let mut keep = vec![false; rows.len()];
        let details = failed.iter().filter(|failed| failed.has_details);
        let details: HashSet<usize> = details.map(|failed| failed.line).collect();
        let mut left = 0;
        for (keep, row) in keep.iter_mut().zip(&rows) {
            if (row.first..=row.last).any(|index| details.contains(&self.number(index))) {
                left = DETAILS;
            }
            *keep = left > 0;
            left = left.saturating_sub(1);
        }
        let mut open: Option<Open> = None;
        for index in 0..rows.len() {
            let row = &rows[index];
            let line = &self.lines[row.first];
            let message = actions_time(line).map_or(&line[..], |(_, end)| &line[end..]);
            let is_blank = message.trim().is_empty();
            let indent = message.len() - message.trim_start().len();
            let follows = index > 0 && rows[index - 1].last + 1 >= row.first;
            if matters[index] {
                keep[index] = true;
                if follows && !is_record(message) && !matters[index - 1] {
                    let before = &self.lines[rows[index - 1].last];
                    keep[index - 1] |= !before.trim().is_empty() && !is_next_test(before);
                }
                open = Some(Open::new(indent));
                continue;
            }
            let Some(after) = open.as_mut() else {
                continue;
            };
            if is_blank {
                if after.blank.replace(index).is_some() {
                    open = None;
                }
                continue;
            }
            if !after.takes(indent, is_record(message)) || is_next_test(message) {
                open = None;
                continue;
            }
            if let Some(blank) = after.blank.take() {
                keep[blank] = true;
            }
            keep[index] = true;
        }
        let end = rows.len().saturating_sub(LAST_LINES);
        for (keep, row) in keep.iter_mut().zip(&rows).skip(end) {
            *keep |= row.last >= from;
        }
        let mut index = 0;
        while index < rows.len() {
            let line = |row: &Row| &self.lines[row.first];
            let frames = rows[index..].iter().map(line);
            let length = frames.take_while(|line| FRAME.is_match(line)).count();
            let frames = index..index + length;
            let is_own = |at: usize| !LIBRARY.is_match(line(&rows[at]));
            if frames.clone().any(is_own) {
                frames.for_each(|at| keep[at] &= is_own(at) || matters[at]);
            }
            index += length + 1;
        }
        let mut keep = keep.into_iter();
        rows.into_iter()
            .filter(|_| keep.next().expect("there is one for each"))
            .collect()
    }

    fn gaps(&self, items: &[Item], rows: &[Row], named: &[bool]) -> Vec<Gap> {
        let passed = items.iter().filter(|item| item.is_about_passed);
        let passed: BTreeMap<usize, &Item> = passed.map(|item| (item.first, item)).collect();
        let ends = rows.iter().map(|row| row.first).chain([self.lines.len()]);
        let starts = [0].into_iter().chain(rows.iter().map(|row| row.last + 1));
        let gap = |(from, to): (usize, usize)| {
            let hidden = (from..to.max(from)).filter(|line| !named[*line]);
            let hidden: Vec<usize> = hidden.collect();
            let (first, last) = match hidden[..] {
                [] => (from, from),
                [first, .., last] => (first, last),
                [only] => (only, only),
            };
            let tests = || passed.range(from..to.max(from)).map(|(_, item)| item);
            let mut gap = Gap {
                first,
                last,
                errors: hidden.iter().filter(|line| self.errors[**line]).count(),
                passed: tests().map(|item| item.passed).sum(),
                chars: hidden
                    .iter()
                    .map(|line| length(&self.lines[*line]) + 1)
                    .sum(),
                is_passed: tests()
                    .map(|item| item.last - item.first + 1)
                    .sum::<usize>()
                    == hidden.len(),
                is_harmless: false,
                kind: GapKind::Marked,
            };
            let has_passed = |line: &usize| {
                let item = passed.range(..=*line).next_back();
                item.is_some_and(|(_, item)| item.last >= *line)
            };
            gap.is_harmless = hidden.iter().all(|line| {
                let text = &self.lines[*line];
                has_passed(line)
                    || text.trim().is_empty()
                    || LIBRARY.is_match(text)
                    || failures::is_named(text)
            });
            let mark = |gap: &Gap| {
                let mut body = Body::default();
                body.push_mark(
                    (self.number(first), self.number(last)),
                    gap.errors,
                    gap.passed,
                );
                length(&body.text)
            };
            if hidden.is_empty() {
                gap.kind = GapKind::Empty;
            } else if gap.chars <= mark(&gap) {
                gap.kind = GapKind::Short;
            }
            gap
        };
        let mut gaps: Vec<Gap> = starts.zip(ends).map(gap).collect();
        let mut start = 0;
        while start < gaps.len() {
            let is_result = |index: usize| {
                let row = &rows[index - 1];
                row.first == row.last && failures::is_named(&self.lines[row.first])
            };
            let is_more = |gap: &Gap| gap.kind == GapKind::Empty || gap.is_passed;
            let mut end = start + 1;
            while end < gaps.len() && is_more(&gaps[start]) && is_result(end) && is_more(&gaps[end])
            {
                end += 1;
            }
            let of: Vec<usize> = (start..end)
                .filter(|index| gaps[*index].kind != GapKind::Empty)
                .collect();
            if let [first, .., last] = of[..] {
                let (from, to) = (gaps[first].first, gaps[last].last);
                let count = of.iter().map(|index| gaps[*index].passed).sum();
                let mut mark = Body::default();
                mark.push_passed((self.number(from), self.number(to)), count);
                let chars: usize = of.iter().map(|index| gaps[*index].chars).sum();
                if length(&mark.text) < chars {
                    of.iter()
                        .for_each(|index| gaps[*index].kind = GapKind::Counted);
                    gaps[last].kind = GapKind::Passed(from);
                    gaps[last].passed = count;
                }
            }
            start = end;
        }
        gaps
    }

    fn lay_out(
        &self,
        items: &[Item],
        rows: &[Row],
        reasons: &Reasons,
        tally: Option<&str>,
    ) -> Body {
        let mut body = Body {
            total_lines: self.number(self.lines.len()) - 1,
            error_lines: self.total_errors(),
            ..Body::default()
        };
        let mut shown = vec![false; self.lines.len()];
        let mut named = self.told.clone();
        for row in rows {
            shown[row.first..=row.last].fill(true);
            for line in items[row.item].alike.iter().flat_map(|alike| &alike.lines) {
                named[*line] = true;
            }
        }
        if self.first > 1 {
            body.push_mark((1, self.first - 1), 0, 0);
            body.gaps.push((1, self.first - 1));
        }
        let mut gaps = self.gaps(items, rows, &named);
        if tally.is_some() {
            for gap in &mut gaps {
                gap.passed = 0;
                if gap.is_passed && gap.kind != GapKind::Empty {
                    gap.kind = GapKind::Counted;
                }
            }
        }
        let is_marked = |gap: &&Gap| !matches!(gap.kind, GapKind::Empty | GapKind::Short);
        body.is_nearly_whole = gaps.iter().filter(is_marked).all(|gap| gap.is_harmless);
        let mut reason: Option<&Reason> = None;
        for (index, gap) in gaps.iter().enumerate() {
            let next = rows.get(index).map(|row| self.number(row.first));
            let is_over = |reason: &mut &Reason| next.is_none_or(|next| next > reason.end);
            if let Some(reason) = reason.take_if(is_over) {
                body.push_reason(reason);
            }
            match gap.kind {
                GapKind::Empty | GapKind::Counted => {}
                GapKind::Short => {
                    for line in (gap.first..=gap.last).filter(|line| !named[*line]) {
                        shown[line] = true;
                        body.text += &self.lines[line];
                        body.text.push('\n');
                    }
                }
                GapKind::Marked => {
                    let lines = (self.number(gap.first), self.number(gap.last));
                    body.push_mark(lines, gap.errors, gap.passed);
                }
                GapKind::Passed(first) => {
                    let (first, last) = (self.number(first), self.number(gap.last));
                    body.push_passed((first, last), gap.passed);
                }
            }
            let Some(row) = rows.get(index) else {
                break;
            };
            let mut lines = row.first..=row.last;
            reason = lines
                .find_map(|line| reasons.of(self.number(line)))
                .or(reason);
            body.text += &row.text;
            body.is_truncated |= row.is_cut;
            if let Some(alike) = &items[row.item].alike {
                body.text += &alike.mark;
                body.text.push('\n');
            }
        }
        body.text += tally.unwrap_or_default();
        let is_shown = |line: &usize| (shown[*line] || named[*line]) && !self.unsaid[*line];
        let errors = (0..shown.len()).filter(|line| self.errors[*line]);
        let (seen, unseen): (Vec<usize>, Vec<usize>) = errors.partition(is_shown);
        body.error_lines_shown = seen.len();
        body.unshown = unseen.first().map(|line| {
            let hidden = |line: &usize| !shown[*line];
            let before = (0..*line).rev().take(LINES_BEFORE);
            let start = before.take_while(hidden).last().unwrap_or(*line);
            let after = (*line..shown.len()).take(LINES_AFTER);
            let end = after.take_while(hidden).last().unwrap_or(*line);
            (self.number(start), self.number(end))
        });
        let mut hidden = (0..shown.len()).filter(|line| !shown[*line]).peekable();
        while let Some(start) = hidden.next() {
            let mut end = start;
            while hidden.next_if_eq(&(end + 1)).is_some() {
                end += 1;
            }
            body.gaps.push((self.number(start), self.number(end)));
        }
        body.is_truncated |= !body.gaps.is_empty();
        body
    }
}

struct Gap {
    first: usize,
    last: usize,
    errors: usize,
    passed: usize,
    chars: usize,
    is_passed: bool,
    is_harmless: bool,
    kind: GapKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GapKind {
    Empty,
    Short,
    Marked,
    Counted,
    Passed(usize),
}

struct Open {
    indent: usize,
    left: usize,
    same_level: usize,
    blank: Option<usize>,
}

impl Open {
    fn new(indent: usize) -> Self {
        Self {
            indent,
            left: AFTER,
            same_level: AFTER_AT_SAME_LEVEL,
            blank: None,
        }
    }

    fn takes(&mut self, indent: usize, is_record: bool) -> bool {
        if indent <= self.indent {
            if self.blank.is_some() || self.same_level == 0 {
                return false;
            }
            self.same_level -= 1;
        }
        if is_record {
            self.left = self.left.min(AFTER_IN_RECORDS);
        }
        let lines = 1 + usize::from(self.blank.is_some());
        match self.left.checked_sub(lines) {
            Some(left) => self.left = left,
            None => return false,
        }
        true
    }
}

fn length(text: &str) -> usize {
    text.chars().count()
}

fn says_nothing(line: &str) -> bool {
    static NOTHING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^\s*(?:(?i:##\[error\]|\[error\]|error:?|fatal:?)\s*)?(?:",
            r"npm (?:ERR!|error)\b.*|.*\bELIFECYCLE\b.*|\S*make(?:\[\d+\])?: .*|ninja: build stopped.*",
            r"|(?i:(?:the )?(?:script|recipe|command|task|job|process|build|step|execution|target|lerna|turbo)\b.*)",
            r"|(?i:.*\b(?:exit(?:ed)?|finished|returned|completed)(?: \w+)* (?:with |non-?zero |exit |status |code |value )+\D{0,3}\d*\W*)",
            r"|(?i:\W*(?:found |there (?:was|were) )?\d+ (?:\w+ )?(?:errors?|problems?|failures?|failed|failing|issues?)\b.*)",
            r"|(?i:\w+:? *\d+ (?:failed|errors?|failures?)\b.*)|(?i:exit (?:status|code):? \d+)",
            r"|FAILURE: Build failed.*|\* What went wrong:|> Task .* FAILED|(?i:\W*failed\W*|\W*failures?:?\W*)",
            r")?\s*$",
        ))
        .expect("the pattern is valid")
    });
    let line = actions_time(line).map_or(line, |(_, end)| &line[end..]);
    NOTHING.is_match(line)
}

#[derive(Default)]
pub struct Names {
    pub text: String,
    unlisted: usize,
    unlisted_chars: usize,
    added: usize,
    whole_reasons: usize,
}

impl Names {
    pub fn add_to(self, body: &mut Body) {
        body.text = self.text + &body.text;
        body.added += self.added;
        body.whole_reasons += self.whole_reasons;
        body.unlisted = self.unlisted;
        body.unlisted_chars = self.unlisted_chars;
    }
}

pub fn list(failed: &[Failed], shown: &HashSet<usize>, reasons: &Reasons, max: usize) -> Names {
    if failed.is_empty() {
        return Names::default();
    }
    let more = if shown.is_empty() { "" } else { "more " };
    let count = plural(failed.len(), &format!("{more}failed test"));
    let mut names = Names {
        text: format!(
            "[{}: {count}, each with the number of its line in the log]\n",
            name()
        ),
        ..Names::default()
    };
    let mut left = max.checked_sub(length(&names.text));
    let mut listed = 0;
    let row = |Failed { name, line, .. }: &Failed| format!("  {line}: {name}\n");
    let rows: usize = failed.iter().map(|failed| length(&row(failed))).sum();
    let mut for_reasons = left.map_or(0, |left| left.saturating_sub(rows));
    for failed in failed {
        let row = row(failed);
        left = left.and_then(|left| left.checked_sub(length(&row)));
        match left {
            Some(_) => {
                listed += 1;
                names.text += &row;
                let reason = reasons.of(failed.line);
                if let Some(reason) = reason.filter(|reason| reason.chars <= for_reasons) {
                    names.text += &reason.text;
                    names.added += reason.chars;
                    names.whole_reasons += usize::from(!reason.is_cut);
                    for_reasons -= reason.chars;
                    left = left.map(|left| left - reason.chars);
                }
            }
            None => {
                names.unlisted += 1;
                names.unlisted_chars += length(&row);
            }
        }
    }
    if listed == 0 {
        names.text.clear();
    }
    names
}
