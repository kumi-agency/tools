use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io};

use regex::Regex;
use serde::Serialize;

use crate::failures::{self, Failed, Runner};
use crate::fold;
use crate::summary;

const MAX_ERRORS: usize = 50;
const MAX_PLACES: usize = 100_000;
const MAX_TEXT: usize = 500;
const MAX_TO_ARROW: usize = 6;
const MAX_TO_STACK: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub text: String,
    pub log_line: usize,
    #[serde(flatten)]
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Place {
    pub file: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedTest {
    pub name: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub log_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Errors {
    pub first: Vec<Found>,
    pub more: usize,
    pub failed_tests: Vec<FailedTest>,
}

pub fn find(log: &Path, dir: &Path) -> io::Result<Errors> {
    let mut finder = Finder {
        dir,
        cargo_dir: None,
        found: Vec::new(),
        more: 0,
        moves: false,
        frame: None,
        heading: None,
        waiting: Waiting::Nothing,
        asserted: Vec::new(),
    };
    let mut tests = failures::Finder::default();
    let mut ends = Vec::new();
    fold::each_text_line(log, |number, text| {
        finder.take(number, text);
        tests.take(number, text);
        if summary::of(text).is_some() {
            ends.push(number);
        }
        ControlFlow::Continue(())
    })?;
    let Finder {
        mut found, more, ..
    } = finder;
    let failed_tests = failed_tests(&tests.finish(), &found, &ends, dir);
    let more = more + found.len().saturating_sub(MAX_ERRORS);
    found.truncate(MAX_ERRORS);
    Ok(Errors {
        first: found,
        more,
        failed_tests,
    })
}

fn failed_tests(tests: &[Failed], errors: &[Found], ends: &[usize], dir: &Path) -> Vec<FailedTest> {
    let next = tests.iter().skip(1).map(|test| test.line);
    let next = next.chain([usize::MAX]);
    let place = |test: &Failed, next: usize| {
        let after = |lines: &[usize]| lines.partition_point(|line| *line <= test.line);
        let end = ends.get(after(ends)).copied().unwrap_or(usize::MAX);
        let start = errors.partition_point(|error| error.log_line <= test.line);
        let own = errors[start..].iter();
        let own = own.take_while(|error| test.has_details && error.log_line < next.min(end));
        own.map(|error| &error.place)
            .find(|place| place.file.is_some())
            .cloned()
    };
    let tests = tests.iter().zip(next);
    let tests = tests.map(|(test, next)| {
        let place = place(test, next).unwrap_or_default();
        FailedTest {
            name: test.name.clone(),
            file: place.file.or_else(|| file_of(test, dir)),
            line: place.line,
            log_line: Some(test.line),
        }
    });
    tests.collect()
}

fn file_of(test: &Failed, dir: &Path) -> Option<String> {
    let between = match test.runner {
        Runner::Pytest => "::",
        Runner::Vitest => " > ",
        _ => return None,
    };
    let file = test.name.split(between).next()?;
    dir.join(file).is_file().then(|| file.to_owned())
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static COLONS: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^(?P<file>[^\s:()\[\]][^:()\[\]]*):(?P<line>\d+)(?::(?P<column>\d+))?(?::| - )")
});
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^(?P<file>[^\s:()\[\]][^:()\[\]]*)\((?P<line>\d+),(?P<column>\d+)\): ")
});
static ESLINT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s+(?P<line>\d+):(?P<column>\d+)\s+error\s"));
static PANIC: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\bpanicked at (?:'.*', )?(?P<file>[^':]+):(?P<line>\d+):(?P<column>\d+):?$")
});
static RUSTC: LazyLock<Regex> = LazyLock::new(|| regex(r"^error(?:\[\w+\])?: "));
static ARROW: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*--> (?P<file>[^:]+):(?P<line>\d+):(?P<column>\d+)$"));
static FRAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"^\s*File "(?P<file>[^"]+)", line (?P<line>\d+)"#));
static ASSERTED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(?P<file>[^\s:][^:]*\.py):(?P<line>\d+): \w+$"));
static THROWN: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\s*(?:Uncaught |\[)?(?:\w+\.)*\w*(?:Error|Exception)(?: \[\w+\])?(?::|$)")
});
static STACK: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^\s+(?:at (?:.*\()?|❯ (?:\S+ )?)(?:file://)?(?P<file>[^():]+(?::[^():]+)?):(?P<line>\d+):(?P<column>\d+)\)?,?$",
    )
});
static MOVES: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\S*make(?:\[\d+\])?: Entering directory "));

enum Waiting {
    Nothing,
    Arrow(usize, usize),
    Stack(usize, usize),
}

struct Finder<'a> {
    dir: &'a Path,
    cargo_dir: Option<PathBuf>,
    found: Vec<Found>,
    more: usize,
    moves: bool,
    frame: Option<Place>,
    heading: Option<String>,
    waiting: Waiting,
    asserted: Vec<usize>,
}

impl Finder<'_> {
    fn take(&mut self, number: usize, text: &str) {
        let line = text.trim_end();
        self.follow(line);
        if !fold::is_error(text) {
            return;
        }
        let place = self.place(line);
        self.waiting = Waiting::Nothing;
        if self.found.len() == MAX_PLACES {
            self.more += 1;
            return;
        }
        let index = self.found.len();
        if place.file.is_none() {
            if RUSTC.is_match(line) {
                self.waiting = Waiting::Arrow(index, MAX_TO_ARROW);
            } else if THROWN.is_match(line) {
                self.waiting = Waiting::Stack(index, MAX_TO_STACK);
            }
            if line.starts_with("E  ") {
                self.asserted.push(index);
            }
        }
        self.found.push(Found {
            text: fold::cut(text.trim(), MAX_TEXT),
            log_line: number,
            place,
        });
    }

    fn follow(&mut self, line: &str) {
        if let Some(found) = ASSERTED.captures(line) {
            let place = self.exists(&found, false);
            for index in self.asserted.drain(..) {
                self.found[index].place = place.clone();
            }
        } else if line.starts_with("___") {
            self.asserted.clear();
        }
        self.waiting = match std::mem::replace(&mut self.waiting, Waiting::Nothing) {
            Waiting::Arrow(index, left) if left > 0 && !line.is_empty() => {
                match ARROW.captures(line) {
                    Some(found) => {
                        self.found[index].place = self.exists(&found, true);
                        Waiting::Nothing
                    }
                    None => Waiting::Arrow(index, left - 1),
                }
            }
            Waiting::Stack(index, left) if left > 0 => match STACK.captures(line) {
                Some(found) if found["file"].starts_with("node:") => Waiting::Stack(index, left),
                Some(found) => {
                    self.found[index].place = self.exists(&found, false);
                    Waiting::Nothing
                }
                None => Waiting::Stack(index, left - 1),
            },
            _ => Waiting::Nothing,
        };
        if let Some(found) = FRAME.captures(line) {
            self.frame = Some(self.exists(&found, false));
        }
        if Path::new(line).is_absolute() && Path::new(line).is_file() {
            self.heading = Some(line.to_owned());
        } else if line.is_empty() {
            self.heading = None;
        }
        self.moves |= MOVES.is_match(line);
    }

    fn place(&mut self, line: &str) -> Place {
        let own = COLONS.captures(line).or_else(|| BRACKETS.captures(line));
        if let Some(found) = own {
            return self.exists(&found, false);
        }
        if let Some(found) = PANIC.captures(line) {
            return self.exists(&found, true);
        }
        if let Some(found) = ESLINT.captures(line)
            && let Some(file) = self.heading.clone()
        {
            return self.at(&file, &found, false);
        }
        match THROWN.is_match(line) {
            true => self.frame.take().unwrap_or_default(),
            false => Place::default(),
        }
    }

    fn exists(&mut self, found: &regex::Captures, is_of_cargo: bool) -> Place {
        self.at(&found["file"], found, is_of_cargo)
    }

    fn at(&mut self, file: &str, found: &regex::Captures, is_of_cargo: bool) -> Place {
        let number = |name: &str| found.name(name)?.as_str().parse().ok();
        let path = Path::new(file);
        if self.moves && path.is_relative() {
            return Place::default();
        }
        let base = match is_of_cargo {
            true => &*self.cargo_dir.get_or_insert_with(|| cargo_dir(self.dir)),
            false => self.dir,
        };
        let whole = base.join(path);
        if !whole.is_file() || number("line").is_none() {
            return Place::default();
        }
        let shown = match base == self.dir {
            true => path,
            false => whole.strip_prefix(self.dir).unwrap_or(&whole),
        };
        Place {
            file: Some(shown.to_string_lossy().into_owned()),
            line: number("line"),
            column: number("column"),
        }
    }
}

fn cargo_dir(dir: &Path) -> PathBuf {
    let manifest = |dir: &&Path| fs::read_to_string(dir.join("Cargo.toml")).ok();
    let with_manifest = |dir| Some((dir, manifest(&dir)?));
    let mut found = dir.ancestors().filter_map(with_manifest).peekable();
    let package = found.peek().map(|(dir, _)| dir.to_path_buf());
    let is_workspace = |text: &str| text.lines().any(|line| line.trim() == "[workspace]");
    let workspace = found.find(|(_, manifest)| is_workspace(manifest));
    let workspace = workspace.map(|(dir, _)| dir.to_path_buf());
    workspace.or(package).unwrap_or_else(|| dir.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str, log: &str) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("ash-errors-{}-{name}", std::process::id()));
        for folder in ["src", "ws/api/src"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in [
            "src/a.rs",
            "a.py",
            "test_a.py",
            "a.js",
            "src/a.ts",
            "a.c",
            "ws/api/src/a.rs",
        ] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::write(dir.join("ws/Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(dir.join("ws/api/Cargo.toml"), "[package]\n").unwrap();
        let path = dir.join("log");
        fs::write(&path, log.replace("DIR", dir.to_str().unwrap())).unwrap();
        let runs_in = if name == "workspace" { "ws/api" } else { "." };
        let errors = find(&path, &dir.join(runs_in)).unwrap();
        assert_eq!(errors.more, 0);
        let whole = format!("{}/", dir.display());
        fs::remove_dir_all(&dir).unwrap();
        let shown = |found: Found| match found.place {
            Place {
                file: Some(file),
                line: Some(line),
                column,
            } => {
                let column = column.map_or(String::new(), |column| format!(":{column}"));
                format!("{}:{line}{column}", file.replace(&whole, "DIR/"))
            }
            place => {
                assert_eq!(place, Place::default());
                "-".to_owned()
            }
        };
        errors.first.into_iter().map(shown).collect()
    }

    #[test]
    fn places_are_read_in_the_forms_of_common_tools() {
        for (name, log, expected) in [
            (
                "rustc",
                "error[E0308]: mismatched types\n --> src/a.rs:3:5\n  |\n\n\
                 error: two\nlines\n  --> src/a.rs:4:1\n\nerror: could not compile `a`\n",
                &["src/a.rs:3:5", "src/a.rs:4:1", "-"][..],
            ),
            (
                "panic",
                "thread 'x' (7) panicked at src/a.rs:8:9:\nassertion failed: a\n\
                 thread 'y' panicked at 'old: form', src/a.rs:9:1\n",
                &["src/a.rs:8:9", "-", "src/a.rs:9:1"],
            ),
            (
                "python",
                "Traceback (most recent call last):\n  File \"test_a.py\", line 1, in <module>\n    \
                 a.f()\n  File \"DIR/a.py\", line 2, in f\n    raise ValueError(1)\nValueError: 1\n\
                 ValueError: from nowhere\n",
                &["-", "DIR/a.py:2", "-"],
            ),
            (
                "pytest",
                "___ test_a ___\n>    f()\ntest_a.py:9: \n_ _ _\nE   ValueError: a\nE   more: b\n\n\
                 a.py:2: ValueError\nFAILED test_a.py::test_a - ValueError: a\n",
                &["-", "a.py:2", "a.py:2", "-"],
            ),
            (
                "node",
                "AssertionError [ERR_ASSERTION]: not equal:\n\n1 !== 2\n\n    at node:assert:1:1\n    \
                 at f (DIR/a.js:2:24)\n    at DIR/a.js:9:9\nTypeError: x\n    at file://DIR/a.js:3:1\n",
                &["DIR/a.js:2:24", "DIR/a.js:3:1"],
            ),
            (
                "tsc",
                "src/a.ts(3,5): error TS2322: x\nsrc/a.ts:4:6 - error TS2322: x\n",
                &["src/a.ts:3:5", "src/a.ts:4:6"],
            ),
            (
                "eslint",
                "\nDIR/a.js\n  1:10  error  Missing semicolon  semi\n\n  2:1  error  x\n",
                &["DIR/a.js:1:10", "-"],
            ),
            (
                "cc",
                "a.c:1:20: error: x\na.py:3: error: y [z]\n",
                &["a.c:1:20", "a.py:3"],
            ),
            (
                "workspace",
                "error: x\n --> api/src/a.rs:3:5\n",
                &["src/a.rs:3:5"],
            ),
        ] {
            assert_eq!(places(name, log), expected, "{name}");
        }
    }

    fn failed(tool: &str, file: &str) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("ash-failed-{}-{tool}", std::process::id()));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join(file), "").unwrap();
        let logs = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/logs");
        let log = fs::read_to_string(format!("{logs}/{tool}-2.txt")).unwrap();
        let log = log.replace("/repo/py", dir.to_str().unwrap());
        let path = dir.join("log");
        fs::write(&path, &log).unwrap();
        let errors = find(&path, &dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let shown = |test: FailedTest| {
            let line = log.lines().nth(test.log_line.unwrap() - 1).unwrap();
            let name = test.name.rsplit([' ', ':', '.', '#']).next().unwrap();
            assert!(line.contains(name), "{line}");
            let place = match (test.file, test.line) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file,
                (None, _) => "-".to_owned(),
            };
            let place = place.replace(dir.to_str().unwrap(), "DIR");
            format!("{} {place}", test.name)
        };
        errors.failed_tests.into_iter().map(shown).collect()
    }

    #[test]
    fn failed_tests_have_the_place_of_their_error() {
        let both = |names: [&str; 2], places: [&str; 2]| {
            let names = names.iter().zip(places);
            names
                .map(|(name, place)| format!("{name} {place}"))
                .collect::<Vec<_>>()
        };
        for (tool, file, names, places) in [
            (
                "cargo",
                "src/lib.rs",
                ["tests::b", "tests::c"],
                ["src/lib.rs:4", "src/lib.rs:5"],
            ),
            (
                "pytest",
                "test_t.py",
                ["test_t.py::test_b", "test_t.py::test_c"],
                ["test_t.py:5", "test_t.py:7"],
            ),
            (
                "vitest",
                "a.test.js",
                ["a.test.js > b", "a.test.js > c"],
                ["a.test.js:4", "a.test.js:5"],
            ),
            (
                "unittest",
                "ut.py",
                ["test_b (ut.T.test_b)", "test_c (ut.T.test_c)"],
                ["DIR/ut.py:6", "DIR/ut.py:8"],
            ),
            ("go", "a_test.go", ["TestB", "TestC"], ["-", "-"]),
            ("jest", "a.test.js", ["b", "c"], ["-", "-"]),
        ] {
            assert_eq!(failed(tool, file), both(names, places), "{tool}");
        }
        assert_eq!(
            failed("pytestq", "test_t.py")[0],
            "test_t.py::test_b test_t.py"
        );
    }

    #[test]
    fn a_place_that_is_not_sure_is_not_given() {
        for (name, log) in [
            ("missing", "b.c:1:20: error: x\n"),
            ("address", "localhost:80: error: x\n12:30:45: error: x\n"),
            (
                "make",
                "make[1]: Entering directory '/x/sub'\na.c:1:20: error: x\n",
            ),
            ("arrow", "error: x\n\n --> src/a.rs:3:5\n"),
            ("go", "    a_test.go:12: failed to run\n"),
        ] {
            let places = places(name, log);
            assert!(!places.is_empty(), "{name}");
            assert!(
                places.iter().all(|place| place == "-"),
                "{name}: {places:?}"
            );
        }
    }
}
