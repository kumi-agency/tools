use std::collections::HashMap;
use std::sync::LazyLock;

use ard::digest::recognise::gist;
use regex::Regex;

use crate::voice::name;

const MIN_PASSED: usize = 4;
const MIN_ALIKE: usize = 3;
const MAX_PLACES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub first: usize,
    pub last: usize,
    pub passed: usize,
    pub is_about_passed: bool,
    pub alike: Option<Alike>,
    pub is_finding: bool,
    pub is_warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alike {
    pub mark: String,
    pub lines: Vec<usize>,
}

pub fn condense(lines: &[String]) -> Vec<Item> {
    let mut alike = alike(lines);
    let is_passed = |line: &&String| PASSED.is_match(line);
    let has_many = lines.iter().filter(is_passed).take(MIN_PASSED).count() == MIN_PASSED;
    let mut items = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if alike.gone[index] {
            index += 1;
            continue;
        }
        let (length, passed) = match has_many {
            true => passed_tests(&lines[index..]),
            false => (0, 0),
        };
        let length = length.max(1);
        items.push(Item {
            first: index,
            last: index + length - 1,
            passed,
            is_about_passed: passed > 0,
            alike: alike.marks.remove(&index),
            is_finding: alike.findings[index],
            is_warning: alike.warnings[index],
        });
        index += length;
    }
    items
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static PASSED: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^test .+ \.\.\. ok(?: <.*>)?$|^\S.* \.\.\. ok \(\d+\w+\)$|^[^\s>].* > .+ PASSED$",
        r"|^\S+\.py::.+ PASSED(?: +\[ *\d+%\])?$|^\[gw\d+\] \[ *\d+%\] PASSED \S+\.py::",
        r"|^\w+ \([\w.]+\) \.\.\. ok$|^\s*--- PASS: \S+ \([\d.]+s\)$|^\s+PASS \[ *[\d.]+s\] \S",
        r"|^\s*ok \d+(?: -)? \S|^\[       OK \] |^Test Case '.*' passed \(",
        r"|^\s*[✓✔√☑] \S",
    ))
});

static FILE_OF_TESTS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*✓ .*\S \((?P<count>\d+) tests?\)(?: \d+m?s)?$"));

static AROUND: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^\s*$|^=== (?:RUN|PAUSE|CONT|NAME) |^\[ RUN      \] |^Test Case '.*' started\.$",
        r"|^\s*# Subtest: |^\s+(?:---|\.\.\.|duration_ms: [\d.]+|type: '\w+')$",
    ))
});

static START: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^=== RUN |^\[ RUN      \] |^Test Case '.*' started\.$|^\s*# Subtest: ")
});

fn passed_tests(lines: &[String]) -> (usize, usize) {
    let (mut length, mut passed) = (0, 0);
    let is_start = START.is_match(&lines[0]);
    for (index, line) in lines.iter().enumerate() {
        if PASSED.is_match(line) {
            length = index + 1;
            passed += FILE_OF_TESTS.captures(line).map_or(1, |found| {
                let count = found["count"].parse();
                count.unwrap_or(1)
            });
        } else if passed == 0 && !is_start || !AROUND.is_match(line) {
            break;
        }
    }
    (length, passed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Weight {
    Warning,
    Error,
}

struct Finding<'a> {
    weight: Weight,
    file: &'a str,
    at: &'a str,
    message: &'a str,
    length: usize,
}

struct Found {
    gone: Vec<bool>,
    findings: Vec<bool>,
    warnings: Vec<bool>,
    marks: HashMap<usize, Alike>,
}

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"^(?P<file>[^\s:()\[\]'"][^:()\[\]]*\.\w+)(?::(?P<a>\d+(?::\d+)?)|\((?P<b>\d+, ?\d+)\)):?(?: -)? (?P<message>\S.+)$"#,
    )
});
static WEIGHT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^(?:(?P<error>(?:fatal )?error\b|[A-Z]{1,6}\d{2,}:? )|(?P<warning>warning\b))|(?P<linter> \([a-z][\w-]+\)$)",
    )
});
static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^(?:(?P<warning>warning)(?:\[\S+\])?: |(?P<rule>[A-Z]{1,6}\d{2,}) (?:\[\*\] )?)(?P<message>\S.*)$",
    )
});
static ARROW: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*--> (?P<file>[^:]+):(?P<at>\d+:\d+)$"));
static BELOW: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\s+(?P<at>\d+:\d+)\s+(?P<weight>error|warning)\s+(?P<message>\S.*)$")
});
static FILE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^[^\s:]+[/\\][^\s:]*\.\w+$|^[^\s:/]+\.\w+$"));
static CODE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\d* +\|"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#"`[^`]*`|'[^']*'|"[^"]*""#));

fn finding<'a>(lines: &'a [String], file: &'a str) -> Option<Finding<'a>> {
    let line = &lines[0];
    let first = *line.as_bytes().first()?;
    if first == b' ' || first == b'\t' {
        let found = BELOW.captures(line).filter(|_| !file.is_empty())?;
        return Some(Finding {
            weight: match &found["weight"] {
                "error" => Weight::Error,
                _ => Weight::Warning,
            },
            file,
            at: found.name("at")?.as_str(),
            message: found.name("message")?.as_str(),
            length: 1,
        });
    }
    if let Some(found) = HEAD.captures(line) {
        let place = ARROW.captures(lines.get(1)?)?;
        let end = lines.iter().position(|line| line.trim().is_empty());
        return Some(Finding {
            weight: match found.name("warning") {
                Some(_) => Weight::Warning,
                None => Weight::Error,
            },
            file: place.name("file")?.as_str(),
            at: place.name("at")?.as_str(),
            message: found.name("message")?.as_str(),
            length: end.map_or(lines.len(), |end| end + 1),
        });
    }
    let found = LINE.captures(line)?;
    let message = found.name("message")?.as_str();
    let kind = WEIGHT.captures(message)?;
    let weight = match kind.name("warning") {
        Some(_) => Weight::Warning,
        None => Weight::Error,
    };
    let code = lines[1..].iter().take_while(|line| CODE.is_match(line));
    let mut length = 1 + code.count();
    if length == 1
        && let Some(caret) = lines.get(2)
        && caret.trim_start().starts_with('^')
    {
        length = 3;
    }
    (weight == Weight::Warning || length == 1).then_some(Finding {
        weight,
        file: found.name("file")?.as_str(),
        at: found.name("a").or(found.name("b"))?.as_str(),
        message,
        length,
    })
}

fn alike(lines: &[String]) -> Found {
    let mut found = Found {
        gone: vec![false; lines.len()],
        findings: vec![false; lines.len()],
        warnings: vec![false; lines.len()],
        marks: HashMap::new(),
    };
    let mut kinds: Vec<Vec<(usize, Finding)>> = Vec::new();
    let mut known: HashMap<(Weight, Vec<u8>), usize> = HashMap::new();
    let mut file = "";
    let mut index = 0;
    while index < lines.len() {
        let Some(finding) = finding(&lines[index..], file) else {
            let line = lines[index].trim_end();
            if FILE.is_match(line) {
                file = line;
            } else if line.is_empty() {
                file = "";
            }
            index += 1;
            continue;
        };
        let length = finding.length;
        let own = match finding.weight {
            Weight::Error => &mut found.findings,
            Weight::Warning => &mut found.warnings,
        };
        own[index..index + length].fill(true);
        let words = finding.message.split_whitespace().collect::<Vec<_>>();
        let kind = gist(&QUOTED.replace_all(&words.join(" "), "''"));
        let place = *known
            .entry((finding.weight, kind))
            .or_insert_with(|| kinds.len());
        if place == kinds.len() {
            kinds.push(Vec::new());
        }
        kinds[place].push((index, finding));
        index += length;
    }
    for kind in kinds.iter().filter(|kind| kind.len() >= MIN_ALIKE) {
        let (first, others) = kind.split_first().expect("there are several");
        let mark = mark(&first.1, others);
        let of = |(start, finding): &(usize, Finding)| *start..*start + finding.length;
        let gone: Vec<usize> = others.iter().flat_map(of).collect();
        let chars: usize = gone
            .iter()
            .map(|line| lines[*line].chars().count() + 1)
            .sum();
        if mark.chars().count() >= chars {
            continue;
        }
        gone.iter().for_each(|line| found.gone[*line] = true);
        let last = of(first).rfind(|line| !lines[*line].trim().is_empty());
        let last = last.unwrap_or(first.0);
        found.marks.insert(last, Alike { mark, lines: gone });
    }
    found
}

fn mark(first: &Finding, others: &[(usize, Finding)]) -> String {
    let names = |finding: &Finding| -> Vec<String> {
        let names = QUOTED.find_iter(finding.message);
        names.map(|name| name.as_str().to_owned()).collect()
    };
    let known = names(first);
    let mut file = "";
    let places = others.iter().take(MAX_PLACES).map(|(_, finding)| {
        let mut place = finding.at.replace(", ", ":").replace(',', ":");
        if finding.file != file {
            file = finding.file;
            place = format!("{file}:{place}");
        }
        if finding.weight == Weight::Error {
            let own = names(finding).into_iter().zip(&known);
            let own = own.filter(|(own, known)| own != *known);
            own.for_each(|(own, _)| place += &format!(" {own}"));
        }
        place
    });
    let places = places.collect::<Vec<_>>().join(", ");
    let more = match others.len().saturating_sub(MAX_PLACES) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let ash = name();
    format!("[{ash}: {} more like this: {places}{more}]", others.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn condensed(text: &str) -> String {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut out = String::new();
        for item in condense(&lines) {
            match item.passed {
                0 => out += &lines[item.first],
                passed => {
                    let (first, last) = (item.first + 1, item.last + 1);
                    out += &format!("({passed} passed, {first}-{last})");
                }
            }
            out.push('\n');
            if let Some(alike) = item.alike {
                out += &alike.mark;
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn tests_that_have_passed_become_a_number() {
        for (text, expected) in [
            (
                "running 6 tests\ntest a ... ok\ntest b ... ok\ntest c ... FAILED\ntest d ... ok\n\
                 test e ... ok\ntest f ... ok\ntest g ... ok\n\ntest result: FAILED\n",
                "running 6 tests\n(2 passed, 2-3)\ntest c ... FAILED\n\
                 (4 passed, 5-8)\n\ntest result: FAILED\n",
            ),
            (
                "=== RUN   TestA\n--- PASS: TestA (0.00s)\n=== RUN   TestB\n--- PASS: TestB (0.00s)\n\
                 === RUN   TestC\n--- PASS: TestC (0.00s)\n=== RUN   TestD\n--- PASS: TestD (0.00s)\n\
                 === RUN   TestE\n    a_test.go:1: no\n--- FAIL: TestE (0.00s)\n",
                "(4 passed, 1-8)\n=== RUN   TestE\n    a_test.go:1: no\n\
                 --- FAIL: TestE (0.00s)\n",
            ),
            (
                "ATest > a() PASSED\n\nATest > b() PASSED\n\nATest > c() PASSED\n\n\
                 ATest > d() PASSED\n\nBUILD SUCCESSFUL in 1s\n",
                "(4 passed, 1-7)\n\nBUILD SUCCESSFUL in 1s\n",
            ),
            (
                "  ✓ a (1 ms)\n  ✓ b\n  ✓ c\n  ✓ d\n  ✕ e\n",
                "(4 passed, 1-4)\n  ✕ e\n",
            ),
            (
                " ✓ a.test.js (7 tests) 3ms\n ✓ b.test.js (1 test) 13ms\n ✓ c.test.js (2 tests)\n \
                 ✓ d.test.js (30 tests) 1ms\n",
                "(40 passed, 1-4)\n",
            ),
            (
                "ok, go\nok, go\nok, go\nok, go\n",
                "ok, go\nok, go\nok, go\nok, go\n",
            ),
        ] {
            assert_eq!(condensed(text), expected);
        }
    }

    #[test]
    fn findings_of_one_kind_are_named_by_their_places() {
        for (text, expected) in [
            (
                "warning: unused variable: `a`\n --> src/a.rs:1:5\n  |\n1 | let a = 1;\n\n\
                 warning: unused variable: `b`\n --> src/a.rs:2:5\n  |\n2 | let b = 1;\n\n\
                 warning: unused import: `c`\n --> src/a.rs:3:5\n  |\n3 | use c;\n\n\
                 warning: unused variable: `d`\n --> src/b.rs:4:5\n  |\n4 | let d = 1;\n\n\
                 warning: `x` (lib) generated 4 warnings\n",
                "warning: unused variable: `a`\n --> src/a.rs:1:5\n  |\n1 | let a = 1;\n\
                 [ash: 2 more like this: src/a.rs:2:5, src/b.rs:4:5]\n\n\
                 warning: unused import: `c`\n --> src/a.rs:3:5\n  |\n3 | use c;\n\n\
                 warning: `x` (lib) generated 4 warnings\n",
            ),
            (
                "\n/w/a.js\n  1:1  warning  Unexpected var        no-var\n  \
                 2:9  error    'x' is not defined    no-undef\n  \
                 3:1  warning  Unexpected var        no-var\n  \
                 4:9  error    'yy' is not defined   no-undef\n  \
                 5:9  error    'zzz' is not defined  no-undef\n  \
                 6:9  error    'x' is not defined    no-undef\n\n",
                "\n/w/a.js\n  1:1  warning  Unexpected var        no-var\n  \
                 2:9  error    'x' is not defined    no-undef\n\
                 [ash: 3 more like this: /w/a.js:4:9 'yy', 5:9 'zzz', 6:9]\n  \
                 3:1  warning  Unexpected var        no-var\n\n",
            ),
            (
                "a.py:1:80: E501 line too long (82 > 79)\na.py:7:80: E501 line too long (99 > 79)\n\
                 b.py:3:80: E501 line too long (80 > 79)\na.py:9:1: F401 'os' imported but unused\n",
                "a.py:1:80: E501 line too long (82 > 79)\n\
                 [ash: 2 more like this: a.py:7:80, b.py:3:80]\n\
                 a.py:9:1: F401 'os' imported but unused\n",
            ),
            (
                "a.ts(1,2): error TS1: no 'x'\na.ts(2,2): error TS1: no 'x'\n\
                 a.ts(3,2): error TS1: no 'x'\n",
                "a.ts(1,2): error TS1: no 'x'\n[ash: 2 more like this: a.ts:2:2, 3:2]\n",
            ),
        ] {
            assert_eq!(condensed(text), expected);
        }
        let error = "a.c:1:2: error: expected ';'\n    1 | int a\n      |      ^\n";
        let text = error.repeat(4);
        assert_eq!(condensed(&text), text);
    }

    #[test]
    fn every_line_is_in_an_item_or_behind_a_mark() {
        let parts = [
            "test a ... ok",
            "",
            "a.py:1:80: E501 line too long",
            "warning: x",
            " --> a.rs:1:2",
            "--- PASS: TestA (0.00s)",
            "/w/a.js",
            "  1:1  error  x  y",
        ];
        let count = parts.len();
        for n in 0..count.pow(5) {
            let picks = (0..10u32).map(|at| parts[n / count.pow(at % 5) % count].to_owned());
            let lines: Vec<String> = picks.collect();
            let mut seen = vec![0; lines.len()];
            for item in condense(&lines) {
                (item.first..=item.last).for_each(|line| seen[line] += 1);
                let alike = item.alike.into_iter().flat_map(|alike| alike.lines);
                alike.for_each(|line| seen[line] += 1);
            }
            assert!(seen.iter().all(|count| *count == 1), "{lines:?}");
        }
    }
}
