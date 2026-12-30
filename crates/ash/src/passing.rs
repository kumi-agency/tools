use std::sync::LazyLock;

use regex::Regex;

use crate::condense::Item;
use crate::failures::Finder;
use crate::fold::plural;
use crate::summary::{self, Summary};
use crate::voice::name;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    lines: (usize, usize),
    passed: usize,
    results: usize,
    counts: [usize; 4],
    packages: usize,
    pub is_counted: bool,
}

static RESULT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^test result: ok\. (\d+) passed; 0 failed(?:; (\d+) ignored)?(?:; (\d+) measured)?(?:; (\d+) filtered out)?(?:; finished in [\d.]+s)?$",
    )
});
const COUNTED: [&str; 4] = ["passed", "ignored", "measured", "filtered out"];

static PACKAGE: LazyLock<Regex> = LazyLock::new(|| regex(r"^ok  \t\S+\t(?:[\d.]+s|\(cached\))$"));

static AROUND: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^     Running (?:unittests |tests/|benches/|examples/)?\S+ \(\S+\)$|^   Doc-tests \S+$",
        r"|^running \d+ tests?$",
        r"|^\?   \t\S+\t\[no test files\]$|^PASS$",
        r"|^PASS \S+(?: \([\d.]+ m?s\))?$|^(?:\S+\.py )?\.+ +\[ *\d+%\]$",
        r"|^\[INFO\] Running [\w.$]+$",
        r"|^\[INFO\] Tests run: \d+, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: .* in \S+$",
    ))
});

static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^ {2,}(?:Compiling|Finished|Running|Doc-tests|Downloading|Downloaded|Updating|Locking|Blocking|Fresh|Dirty",
        r"|Checking|Adding|Building|Installing|Installed|Executable|Packaging|Starting) \S.*$",
        r"|^ *Nextest run ID .*$|^[─-]{8,}$|^test .* \.\.\. ignored(?:, .*)?$",
        r"|^=+ test session starts.* =+$|^(?:platform \w+ -- |cachedir: |rootdir: |configfile: |testpaths: |plugins: |metadata: |asyncio: ).*$",
        r"|^(?:collecting \.\.\. *)+(?:collected \d+ items?.*)?$|^collected \d+ items?.*$|^bringing up nodes\.\.\.$|^\d+ workers \[\d+ items\]$",
        r"|^(?:\S+\.py )?[.sxX]+(?: +\[ *\d+%\])?$",
        r"|^\S+\.py::.+ (?:SKIPPED|XFAIL|XPASS)(?: \(.*\)?)?(?: +\[ *\d+%\])?$",
        r"|^\[gw\d+\] \[ *\d+%\] (?:SKIPPED|XFAIL|XPASS) .*$|^\w+ \([\w.]+\) \.\.\. (?:skipped|expected failure).*$",
        r"|^-- Docs: https://docs\.pytest\.org/.*$|^Snapshots: +0 total$|^Time: +[\d.]+ m?s.*$|^Ran all test suites\b.*$",
        r"|^ RUN  v[\d.]+ .*$|^ +(?:Start at|Duration) .*$|^TAP version \d+$|^\d+\.\.\d+$",
        r"|^(?:#|ℹ) (?:tests|suites|cancelled|skipped|todo|duration_ms) [\d.]+$",
        r"|^> Task :\S+(?: (?:UP-TO-DATE|NO-SOURCE|FROM-CACHE|SKIPPED))?$",
    ))
});

static WARNING: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^warning\b|\b\w*Warning: |^npm (?:WARN|warn)\b|\bWARN(?:ING)?\b|^\S+: warning\b")
});
static WARNINGS: LazyLock<Regex> = LazyLock::new(|| regex(r"^=+ warnings summary.* =+$"));
static ARROW: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*--> \S"));

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

fn has_failure(lines: &[String]) -> bool {
    let mut finder = Finder::default();
    for (index, line) in lines.iter().enumerate() {
        finder.take(index, line);
    }
    let is_result = |line: &String| summary::of(line) == Some(Summary::Result);
    !finder.finish().is_empty() || lines.iter().any(is_result)
}

pub fn has_count(lines: &[String]) -> bool {
    lines.iter().any(|line| summary::is_of_tests(line))
}

pub fn is_noise(line: &str) -> bool {
    static PROGRESS: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^(?:\S+\.py )?[.sxXFE]+(?: +\[ *\d+%\])?$"));
    AROUND.is_match(line) || NOISE.is_match(line) || PROGRESS.is_match(line)
}

pub fn is_head_of_warning(line: &str) -> bool {
    WARNING.is_match(line) || ARROW.is_match(line)
}

fn mark_warnings(lines: &[String], items: &mut [Item]) {
    let mut in_section = false;
    let mut open: Option<usize> = None;
    for item in items {
        let line = &lines[item.first];
        let indent = line.len() - line.trim_start().len();
        if WARNINGS.is_match(line) {
            in_section = true;
        } else if line.starts_with("===") || line.starts_with("-- Docs: ") {
            in_section = false;
        }
        if line.trim().is_empty() {
            open = None;
        } else if item.is_warning || WARNING.is_match(line) {
            open = Some(indent);
        } else if open.is_some_and(|open| indent <= open) {
            open = None;
        }
        item.is_warning = in_section || open.is_some();
    }
}

impl Tally {
    pub fn take(lines: &[String], items: &mut [Item]) -> Option<Self> {
        let is_counted = has_count(lines);
        let is_about = |item: &Item| {
            let line = &lines[item.first];
            item.is_about_passed || PACKAGE.is_match(line) || AROUND.is_match(line)
        };
        if !(is_counted || items.iter().any(is_about)) || has_failure(lines) {
            return None;
        }
        mark_warnings(lines, items);
        let mut tally = Self {
            is_counted,
            ..Self::default()
        };
        let is_noise =
            |item: &Item, line: &str| is_counted && !item.is_warning && NOISE.is_match(line);
        let is_result = |item: &&Item| RESULT.is_match(&lines[item.first]);
        let is_only_result = items.iter().filter(is_result).take(2).count() < 2;
        for item in items.iter_mut().filter(|item| item.alike.is_none()) {
            let line = &lines[item.first];
            tally.passed += item.passed;
            if let Some(found) = RESULT.captures(line).filter(|_| !is_only_result) {
                tally.results += 1;
                for (count, found) in tally.counts.iter_mut().zip(found.iter().skip(1)) {
                    *count += found.map_or(0, |found| found.as_str().parse().unwrap_or(0));
                }
                item.is_about_passed = true;
            } else if PACKAGE.is_match(line) {
                tally.packages += 1;
                item.is_about_passed = true;
            } else {
                item.is_about_passed |= AROUND.is_match(line) || is_noise(item, line);
            }
        }
        for backwards in [false, true] {
            let mut is_beside = false;
            let mut mark = |item: &mut Item| match lines[item.first].trim().is_empty() {
                true => item.is_about_passed |= is_beside,
                false => is_beside = item.is_about_passed,
            };
            match backwards {
                false => items.iter_mut().for_each(&mut mark),
                true => items.iter_mut().rev().for_each(&mut mark),
            }
        }
        let mut about = items.iter().filter(|item| item.is_about_passed);
        if let Some(first) = about.next() {
            let last = about.next_back().unwrap_or(first);
            tally.lines = (first.first, last.last);
        } else if !is_counted {
            return None;
        }
        Some(tally)
    }

    pub fn text(&self, first: usize) -> String {
        let mut parts = Vec::new();
        if self.results > 0 {
            let programs = plural(self.results, "test program");
            let mut text = format!("{} passed in {programs}", plural(self.counts[0], "test"));
            for (count, what) in self.counts.iter().zip(COUNTED).skip(1) {
                if *count > 0 {
                    text += &format!(", {count} {what}");
                }
            }
            parts.push(text);
        } else if self.passed > 0 {
            parts.push(format!("{} passed", plural(self.passed, "test")));
        }
        if self.packages > 0 {
            parts.push(format!("{} passed", plural(self.packages, "package")));
        }
        if self.is_counted && self.results == 0 && self.packages == 0 {
            return String::new();
        }
        if self.is_counted {
            return format!("[{}: {}]\n", name(), parts.join(", "));
        }
        if parts.is_empty() {
            parts.push("tests passed".to_owned());
        }
        let (from, to) = (first + self.lines.0, first + self.lines.1);
        let (ash, parts) = (name(), parts.join(", "));
        format!("[{ash}: {parts}; their output in lines {from}-{to} is left out]\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::condense::condense;

    fn left(log: &str) -> String {
        let lines: Vec<String> = log.lines().map(str::to_owned).collect();
        let mut items = condense(&lines);
        let tally = Tally::take(&lines, &mut items);
        let stays = items.iter().filter(|item| !item.is_about_passed);
        let mut text: String = stays.map(|item| lines[item.first].clone() + "\n").collect();
        text += &tally.map_or(String::new(), |tally| tally.text(1));
        text
    }

    #[test]
    fn one_line_stands_for_tests_that_have_passed() {
        let cargo = "     Running unittests src/lib.rs (target/debug/deps/a-1f)\n\nrunning 5 tests\n\
                     test a ... ok\ntest b ... ok\ntest c ... ignored, slow\ntest d ... ok\n\
                     test e ... ok\n\n\
                     test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; \
                     finished in 0.01s\n\n";
        let doc = "   Doc-tests a\n\nrunning 0 tests\n\n\
                   test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; \
                   finished in 0.00s\n\n";
        for (name, log, expected) in [
            (
                "cargo",
                format!("warning: unused\n --> a.rs:1:1\n\n    Finished in 1s\n{cargo}{doc}"),
                "warning: unused\n --> a.rs:1:1\n\
                 [ash: 4 tests passed in 2 test programs, 1 ignored, 3 filtered out]\n",
            ),
            (
                "cargo, one program",
                format!("{cargo}done\n"),
                "test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; \
                 finished in 0.01s\n\ndone\n",
            ),
            (
                "go",
                "ok  \tx/a\t0.01s\n?   \tx/b\t[no test files]\nok  \tx/c\t(cached)\n\
                 ok  \tx/d\t0.1s\tcoverage: 80.0% of statements\n\
                 ok  \tx/e\t0.1s [no tests to run]\n"
                    .to_owned(),
                "ok  \tx/d\t0.1s\tcoverage: 80.0% of statements\nok  \tx/e\t0.1s [no tests to run]\n\
                 [ash: 2 packages passed]\n",
            ),
            (
                "jest",
                "PASS src/a.test.js\nPASS src/b.test.js (5.1 s)\n  ● Console\n\n    console.log\n\n\
                 Tests:       9 passed, 9 total\n"
                    .to_owned(),
                "  ● Console\n\n    console.log\n\nTests:       9 passed, 9 total\n",
            ),
            (
                "pytest",
                "collected 9 items\n\ntests/test_a.py ...   [ 33%]\ntests/test_b.py ..s.   [ 77%]\n\
                 ..   [100%]\n\n===== 8 passed, 1 skipped in 0.1s =====\n"
                    .to_owned(),
                "===== 8 passed, 1 skipped in 0.1s =====\n",
            ),
            (
                "maven",
                "[INFO] Running a.B\n\
                 [INFO] Tests run: 3, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.1 s -- in a.B\n\
                 [INFO] Tests run: 3, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n"
                    .to_owned(),
                "[INFO] Tests run: 3, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n",
            ),
        ] {
            assert_eq!(left(&log), expected, "{name}");
        }
    }

    #[test]
    fn a_log_with_a_failure_or_without_tests_stays() {
        for log in [
            "running 1 test\ntest a ... FAILED\n\nrunning 1 test\n",
            "running 1 test\n\ntest result: FAILED. 0 passed; 1 failed\n",
            "PASS a.test.js\nTests:       1 failed, 9 passed, 10 total\n",
            "   Compiling a v0.1.0\n\n    Finished in 1s\n",
            "     Running a script\nok  a 1s\n",
        ] {
            assert_eq!(left(log), log);
        }
    }
}
