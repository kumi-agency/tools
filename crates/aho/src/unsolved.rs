use std::cell::OnceCell;
use std::path::Path;

use ash::cmdline::Script;
use ash::errors::{self, Errors, FailedTest};
use ash::protocol::Status;
use ash::record::Record;
use ash::rerun;
use ash::session::{Session, State};

use crate::evidence::{failure, is_check, tells_of_failure};

const MAX_LOOKED_AT: usize = 200;

struct Ended {
    record: Record,
    called: Option<Called>,
    has_passed: OnceCell<bool>,
    errors: OnceCell<Errors>,
}

impl Ended {
    fn new(record: Record) -> Self {
        Self {
            called: Called::of(&record.job.script),
            has_passed: OnceCell::new(),
            errors: OnceCell::new(),
            record,
        }
    }

    fn has_passed(&self) -> bool {
        *self
            .has_passed
            .get_or_init(|| failure(&self.record).is_none())
    }

    fn dir(&self) -> &Path {
        self.record.job.place.dir.as_path()
    }

    fn errors(&self) -> &Errors {
        let log = self.record.job.log.as_path();
        self.errors
            .get_or_init(|| errors::find(log, self.dir()).unwrap_or_default())
    }

    fn has_really_failed(&self) -> bool {
        let outcome = &self.record.outcome;
        if outcome.status != Status::Exited {
            return true;
        }
        if outcome.is_ok() {
            return !self.has_passed();
        }
        let found = self.errors();
        let mut errors = found.first.iter();
        !found.failed_tests.is_empty()
            || errors.any(|error| error.place.file.is_some())
            || rerun::result(&self.record).is_some_and(|result| tells_of_failure(&result))
    }

    fn is_settled_by(&self, newer: &[&Self]) -> bool {
        let is_same = |other: &&Self| other.record.job.script == self.record.job.script;
        if newer.iter().any(is_same) {
            return true;
        }
        let Some(failed) = &self.called else {
            return false;
        };
        let of_it = |is_it: &dyn Fn(&Called) -> bool| -> Vec<&Self> {
            let all = newer.iter().copied();
            all.filter(|other| other.called.as_ref().is_some_and(is_it))
                .collect()
        };
        let ran_all = |other: &&Self| {
            let stops = other.called.as_ref().is_some_and(Called::stops_early);
            !stops || other.has_passed()
        };
        if of_it(&|called| called.is_wider_than(failed))
            .iter()
            .any(ran_all)
        {
            return true;
        }
        let mut passed = of_it(&|called| called.head == failed.head);
        passed.retain(|other| other.has_passed());
        if passed.is_empty() {
            return false;
        }
        let tests = &self.errors().failed_tests;
        let is_named = |test: &FailedTest| {
            let mut called = passed.iter().filter_map(|other| other.called.as_ref());
            called.any(|called| called.names(test))
        };
        !tests.is_empty() && tests.iter().all(is_named)
    }
}

pub fn failed_and_not_run_again(
    session: &Session,
    state: &State,
    latest: &[Record],
    max: usize,
) -> Vec<Record> {
    let has_ended = |record: &Record| {
        let status = record.outcome.status;
        matches!(status, Status::Exited | Status::Timeout | Status::Signaled)
    };
    let records = session.records().take(MAX_LOOKED_AT);
    let records = records.take_while(|record| record.job.run >= state.first_run);
    let mut newer: Vec<Ended> = Vec::new();
    let mut found = Vec::new();
    for record in records.filter(has_ended) {
        let place = &record.job.place.dir;
        let Some(last) = latest.iter().find(|last| last.job.place.dir == *place) else {
            continue;
        };
        let ended = Ended::new(record);
        let here = newer.iter().filter(|other| other.dir() == ended.dir());
        let is_unsolved = last.job.run > ended.record.job.run
            && is_check(&ended.record)
            && !ended.is_settled_by(&here.collect::<Vec<_>>())
            && ended.has_really_failed();
        if is_unsolved {
            found.push(ended.record.clone());
            if found.len() == max {
                break;
            }
        }
        newer.push(ended);
    }
    found
}

const ALONE: [&str; 9] = [
    "jest", "mocha", "phpunit", "pytest", "rspec", "tsc", "unittest", "vitest", "eslint",
];
const VERBS: [&str; 8] = [
    "build", "check", "clippy", "lint", "nextest", "test", "tests", "vet",
];
const TASKERS: [&str; 11] = [
    "ant", "gmake", "gradle", "gradlew", "just", "make", "mvn", "mvnw", "ninja", "rake", "task",
];
const NARROW: [&str; 21] = [
    "-E",
    "-g",
    "-k",
    "-m",
    "-p",
    "-run",
    "-t",
    "--bin",
    "--example",
    "--filter",
    "--grep",
    "--only",
    "--package",
    "--run",
    "--test",
    "--testNamePattern",
    "--testPathPattern",
    "--tests",
    "--lib",
    "--bins",
    "--doc",
];
const WITHOUT_VALUE: [&str; 3] = ["--lib", "--bins", "--doc"];
const NEUTRAL: [&str; 21] = [
    "-q",
    "-qq",
    "-v",
    "-vv",
    "-vvv",
    "-x",
    "-s",
    "--",
    "--bail",
    "--color",
    "--fail-fast",
    "--failed-first",
    "--ff",
    "--maxfail",
    "--no-capture",
    "--no-fail-fast",
    "--nocapture",
    "--quiet",
    "--tb",
    "--verbose",
    "-ra",
];
const LAST_FAILED: [&str; 3] = ["--lf", "--last-failed", "--onlyFailures"];
const ALL: [&str; 5] = [".", "./...", "--all", "--all-targets", "--workspace"];
const MIN_NAME: usize = 3;

#[derive(Debug, PartialEq, Eq)]
struct Called {
    head: Vec<String>,
    names: Vec<String>,
    others: Vec<String>,
}

impl Called {
    fn of(script: &Script) -> Option<Self> {
        let outline;
        let only = match &script.steps[..] {
            [step] => step.commands.first().and_then(|only| only.shell.as_ref()),
            _ => None,
        };
        let steps = match only {
            Some(text) => {
                outline = Script::outline(text.0.to_str()?)?;
                &outline.steps
            }
            None => &script.steps,
        };
        let commands = steps.iter().filter_map(|step| step.commands.first());
        let words = commands.map(|command| {
            let words = command.argv.iter().map(|word| word.shown().into_owned());
            words.collect::<Vec<String>>()
        });
        let mut called = words.filter_map(Self::read);
        let first = called.next()?;
        called.next().is_none().then_some(first)
    }

    fn read(words: Vec<String>) -> Option<Self> {
        let name = |word: &String| {
            let file = Path::new(word).file_name()?.to_str()?;
            Some(file.strip_suffix(".exe").unwrap_or(file).to_owned())
        };
        let is_alone = |word: &String| name(word).is_some_and(|name| ALONE.contains(&&*name));
        let program = name(words.first()?)?;
        let (start, head) = match words.iter().take(4).position(is_alone) {
            Some(at) => (at + 1, vec![name(&words[at])?]),
            None => {
                let is_verb = |word: &String| VERBS.contains(&&**word);
                let at = words.iter().skip(1).take(3).position(is_verb)? + 2;
                let between = words[1..at].iter().cloned();
                (at, [program.clone()].into_iter().chain(between).collect())
            }
        };
        let mut called = Self {
            head,
            names: Vec::new(),
            others: Vec::new(),
        };
        let takes_tasks = TASKERS.contains(&&*program);
        let mut rest = words[start..].iter();
        while let Some(word) = rest.next() {
            let option = word.split_once('=').map_or(&**word, |(option, _)| option);
            if NEUTRAL.contains(&option) || ALL.contains(&option) {
                if matches!(option, "--bail" | "--fail-fast" | "--maxfail" | "-x") {
                    called.others.push("-x".to_owned());
                }
            } else if NARROW.contains(&option) {
                called.names.push(match word.split_once('=') {
                    Some((_, value)) => value.to_owned(),
                    None if WITHOUT_VALUE.contains(&option) => word.clone(),
                    None => rest.next().unwrap_or(word).clone(),
                });
            } else if word.starts_with('-') || takes_tasks {
                called.others.push(word.clone());
            } else {
                called.names.push(word.clone());
            }
        }
        Some(called)
    }

    fn stops_early(&self) -> bool {
        self.others.iter().any(|option| option == "-x")
    }

    fn options(&self) -> impl Iterator<Item = &String> {
        let others = self.others.iter();
        others.filter(|option| *option != "-x" && !LAST_FAILED.contains(&option.as_str()))
    }

    fn is_wider_than(&self, other: &Self) -> bool {
        let includes = |head: &[String]| match (&self.head[..], head) {
            ([a, test], [b, build]) => {
                let is_part = matches!(&**build, "build" | "check") && test == "test";
                a == b && a == "cargo" && is_part
            }
            _ => false,
        };
        (self.head == other.head || includes(&other.head))
            && self.names.iter().all(|name| other.names.contains(name))
            && self.options().eq(other.options())
    }

    fn names(&self, test: &FailedTest) -> bool {
        let is_it = |name: &String| {
            let file = test.file.as_ref();
            *name == test.name
                || name.len() >= MIN_NAME
                    && (test.name.contains(&**name)
                        || name.contains(&*test.name)
                        || file
                            .is_some_and(|file| file.ends_with(&**name) || name.ends_with(&**file)))
        };
        self.names.iter().any(is_it)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn called(line: &str) -> Called {
        let script = Script::from_shell(&line.into());
        Called::of(&script).unwrap_or_else(|| panic!("{line}"))
    }

    #[test]
    fn a_command_without_what_narrows_it_is_wider() {
        for (wide, narrow) in [
            ("pytest", "pytest -q tests/test_a.py"),
            ("python3 -m pytest -q", ".venv/bin/pytest -k one tests"),
            ("pytest --lf", "pytest -q"),
            ("cargo test", "cargo test -p ash --test run one"),
            ("cargo test -p ash", "cargo test -p ash --lib"),
            ("cargo test -p ash", "cargo check -p ash"),
            ("go test ./...", "go test ./a -run One"),
            ("npx vitest run", "npx vitest run src/a.test.ts -t one"),
            ("cd a && pytest", "cd a && pytest test_a.py | tail -3"),
            ("gradle test", "gradle test --tests One"),
        ] {
            let (wide, narrow) = (called(wide), called(narrow));
            assert!(wide.is_wider_than(&narrow), "{wide:?} {narrow:?}");
        }
        for (one, other) in [
            ("pytest test_a.py", "pytest test_b.py"),
            ("pytest test_a.py", "pytest"),
            ("cargo test", "cargo clippy"),
            ("cargo test -p ash", "cargo test -p aho"),
            ("cargo test", "cargo test --features x"),
            ("cargo test", "cargo test --release one"),
            ("go vet ./...", "go test ./..."),
            ("gradle test", "gradle test build"),
            ("pytest", "vitest"),
        ] {
            let (one, other) = (called(one), called(other));
            assert!(!one.is_wider_than(&other), "{one:?} {other:?}");
        }
        for line in ["make", "./run-all.sh", "pytest; cargo test"] {
            let script = Script::from_shell(&line.into());
            assert_eq!(Called::of(&script), None, "{line}");
        }
    }

    #[test]
    fn a_test_is_named_by_its_file_or_a_part_of_its_name() {
        let test = |name: &str, file: Option<&str>| FailedTest {
            name: name.to_owned(),
            file: file.map(str::to_owned),
            line: None,
            log_line: None,
        };
        let bad = test("tests/test_bad.py::test_one", Some("tests/test_bad.py"));
        assert!(called("pytest tests/test_bad.py").names(&bad));
        assert!(called("pytest -k test_one").names(&bad));
        assert!(called("pytest -q test_bad.py").names(&bad));
        assert!(!called("pytest tests/test_good.py").names(&bad));
        assert!(!called("pytest").names(&bad));
        let unit = test("store::reads_a", None);
        assert!(called("cargo test reads_a").names(&unit));
        assert!(called("cargo test tb").names(&test("tb", None)));
        assert!(!called("cargo test -p ab reads_b").names(&unit));
    }
}
