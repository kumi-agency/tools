use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::{Captures, Regex, RegexSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Pytest,
    Unittest,
    Cargo,
    CargoBuild,
    Nextest,
    Go,
    Jest,
    Vitest,
    Mocha,
    Node,
    Bun,
    Deno,
    Playwright,
    Counted,
    Phpunit,
    Ctest,
    Gtest,
    Dotnet,
    Xctest,
    Swift,
    Xcode,
    Gradle,
    Maven,
    Tsc,
    Make,
}

impl Kind {
    pub fn can_be_silent(self) -> bool {
        use Kind::{CargoBuild, Gradle, Make, Maven, Tsc};
        matches!(self, CargoBuild | Gradle | Make | Maven | Tsc)
    }

    pub fn has_several_results(self) -> bool {
        matches!(self, Self::Cargo | Self::Go | Self::Dotnet)
    }

    pub fn is_only_direct(self) -> bool {
        matches!(self, Self::Tsc | Self::Make)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Tests(Option<usize>),
    Build,
    Make,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ok,
    Nothing,
    Failed(What),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct End {
    pub kind: Kind,
    pub line: usize,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Pytest,
    Ran,
    Result,
    Cargo,
    CargoTold,
    CargoTargets,
    CargoBroken,
    CargoFinished,
    CargoRunning,
    Nextest,
    GoPackage,
    GoEmpty,
    GoFailed,
    JestSuites,
    JestTests,
    JestNothing,
    VitestFiles,
    VitestTests,
    VitestErrors,
    VitestNothing,
    Passing,
    Failing,
    NodeTests,
    NodeCount,
    BunFailed,
    BunRan,
    Deno,
    PlaywrightStart,
    PlaywrightFailed,
    Counted,
    PhpunitOk,
    PhpunitTests,
    PhpunitNothing,
    Ctest,
    CtestNothing,
    Gtest,
    GtestFailed,
    Dotnet,
    DotnetAll,
    Xctest,
    Swift,
    Xcode,
    GradleTests,
    GradleEnd,
    MavenTests,
    MavenEnd,
    MavenBroken,
    Tsc,
    Make,
}

const SIGNS: [(Sign, &str); 48] = [
    (
        Sign::Pytest,
        r"^(?:=+ )?((?:\d+ [a-z]+, )*\d+ [a-z]+|no tests ran) in [\d.]+s(?: \([\d:]+\))?(?: =+)?$",
    ),
    (Sign::Ran, r"^Ran (\d+) tests? in [\d.]+s$"),
    (
        Sign::Result,
        r"^(OK|FAILED|NO TESTS RAN)(?: \(((?:[a-z ]+=\d+(?:, )?)+)\))?$",
    ),
    (
        Sign::Cargo,
        r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; \d+ ignored; (\d+) measured; ",
    ),
    (
        Sign::CargoTold,
        r"^error: (?:test failed, to rerun pass |doctest failed, to rerun pass )",
    ),
    (Sign::CargoTargets, r"^error: (\d+) targets? failed:$"),
    (
        Sign::CargoBroken,
        r"^error: could not compile `.*` \(.*\)(?: due to .*)?$",
    ),
    (
        Sign::CargoFinished,
        r"^    Finished `.*` profile \[.*\] target\(s\) in ",
    ),
    (
        Sign::CargoRunning,
        r"^     Running (?:unittests |tests/|benches/|examples/|.* \()|^   Doc-tests \S+$",
    ),
    (
        Sign::Nextest,
        r"^ *Summary \[ *[\d.]+s\] +(?:\d+/)?(\d+) tests? run: (\d+ passed.*)$",
    ),
    (
        Sign::GoPackage,
        r"^(?:(ok)  |FAIL)\t(\S+)(?:\t(?:[\d.]+s|\(cached\)))?(.*)$",
    ),
    (Sign::GoEmpty, r"^\?   \t(\S+)\t\[no test files\]$"),
    (Sign::GoFailed, r"^FAIL$"),
    (Sign::JestSuites, r"^Test Suites: (.*\d+ total)$"),
    (Sign::JestTests, r"^Tests: +(.*\d+ total)$"),
    (Sign::JestNothing, r"^No tests found, exiting with code 0$"),
    (Sign::VitestFiles, r"^ Test Files  (.*\(\d+\)|no tests)$"),
    (Sign::VitestTests, r"^      Tests  (.*\(\d+\)|no tests)$"),
    (
        Sign::VitestErrors,
        r"^(?:     Errors|Type Errors)  [1-9]\d* errors?$",
    ),
    (
        Sign::VitestNothing,
        r"^No test files found, exiting with code 0$",
    ),
    (Sign::Passing, r"^  (\d+) passing \(\d+\w+\)$"),
    (Sign::Failing, r"^  ([1-9]\d*) failing$"),
    (Sign::NodeTests, r"^(?:#|ℹ) tests (\d+)$"),
    (Sign::NodeCount, r"^(?:#|ℹ) (fail|cancelled) +(\d+)$"),
    (Sign::BunFailed, r"^ ([1-9]\d*) fail$"),
    (Sign::BunRan, r"^Ran (\d+) tests? across \d+ files?\."),
    (
        Sign::Deno,
        r"^(ok|FAILED) \| (\d+) passed(?: \([^)]*\))? \| (\d+) failed",
    ),
    (
        Sign::PlaywrightStart,
        r"^Running \d+ tests? using \d+ workers?",
    ),
    (Sign::PlaywrightFailed, r"^  ([1-9]\d*) failed$"),
    (
        Sign::Counted,
        r"^((?:\d+ [a-z]+, )?(\d+) (?:runs|tests?|examples?)(?:, \d+ assertions)?, \d+ failures?(?:, .*)?)$",
    ),
    (Sign::PhpunitOk, r"^OK \((\d+) tests?, \d+ assertions?\)$"),
    (Sign::PhpunitTests, r"^Tests: (\d+), Assertions: \d+(.*)\.$"),
    (Sign::PhpunitNothing, r"^No tests executed!$"),
    (
        Sign::Ctest,
        r"^\d+% tests passed(?:, (\d+) tests? failed)? out of \d+$",
    ),
    (Sign::CtestNothing, r"^No tests were found!!!$"),
    (
        Sign::Gtest,
        r"^\[==========\] (\d+) tests? from \d+ test (?:suites?|cases?) ran\.",
    ),
    (
        Sign::GtestFailed,
        r"^\[  FAILED  \] (\d+) tests?, listed below:$",
    ),
    (
        Sign::Dotnet,
        r"^(?:Passed|Failed)! +- Failed: +(\d+), Passed: +(\d+), Skipped: +\d+, Total: +\d+,.* - (\S+)",
    ),
    (
        Sign::DotnetAll,
        r"^Test summary: total: (\d+), failed: (\d+), ",
    ),
    (
        Sign::Xctest,
        r"^\s*Executed (\d+) tests?, with (?:\d+ tests? skipped and )?(\d+) failures? ",
    ),
    (
        Sign::Swift,
        r"^\S+\s+Test run with (\d+) tests?.* (passed|failed) after ",
    ),
    (Sign::Xcode, r"^\*\* (TEST|BUILD) (SUCCEEDED|FAILED) \*\*$"),
    (Sign::GradleTests, r"^\d+ tests? completed, (\d+) failed"),
    (Sign::GradleEnd, r"^BUILD (SUCCESSFUL|FAILED) in \d"),
    (
        Sign::MavenTests,
        r"^\[\w+\] Tests run: \d+, Failures: (\d+), Errors: (\d+), Skipped: \d+$",
    ),
    (
        Sign::MavenEnd,
        r"^\[(?:INFO|ERROR)\] BUILD (SUCCESS|FAILURE)$",
    ),
    (
        Sign::MavenBroken,
        r"^\[ERROR\] Failed to execute goal \S+ .*on project ",
    ),
    (
        Sign::Tsc,
        r"^(?:\S.*\(\d+,\d+\): |\S+:\d+:\d+ - )?error TS\d+: |^Found [1-9]\d* errors?(?: in |\.)",
    ),
];

const MAKE: &str = r"^g?make: \*\*\* ";

static FORMS: LazyLock<Vec<(Sign, Regex)>> = LazyLock::new(|| {
    let forms = SIGNS.iter().copied().chain([(Sign::Make, MAKE)]);
    let regex = |pattern| Regex::new(pattern).expect("the pattern is valid");
    forms
        .map(|(sign, pattern)| (sign, regex(pattern)))
        .collect()
});
static ANY: LazyLock<RegexSet> = LazyLock::new(|| {
    let patterns = FORMS.iter().map(|(_, pattern)| pattern.as_str());
    RegexSet::new(patterns).expect("the patterns are valid")
});
static COUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+) ([a-z]+(?: [a-z]+)?)").expect("the pattern is valid"));

fn count(text: &str, names: &[&str]) -> usize {
    let found = COUNT.captures_iter(text);
    let found = found.filter(|found| {
        let name = &found[2];
        let first = name.split(' ').next().unwrap_or(name);
        names.contains(&name) || names.contains(&first)
    });
    found.map(|found| number(&found, 1)).sum()
}

fn number(found: &Captures, group: usize) -> usize {
    let text = found.get(group).map_or("", |found| found.as_str());
    text.parse().unwrap_or(0)
}

fn tests(failed: usize) -> State {
    State::Failed(What::Tests(Some(failed).filter(|failed| *failed > 0)))
}

fn state_of(failed: usize, ran: usize) -> State {
    match (failed, ran) {
        (0, 0) => State::Nothing,
        (0, _) => State::Ok,
        (failed, _) => tests(failed),
    }
}

#[derive(Default)]
struct Cargo {
    failed: usize,
    failing: usize,
    ran: usize,
    results: usize,
    running: usize,
    is_told: bool,
    was_told_after: bool,
    targets: usize,
    last_failed: bool,
    line: usize,
}

impl Cargo {
    fn is_empty(&self) -> bool {
        self.results == 0 && !self.is_told
    }

    fn state(&self) -> State {
        let has_failed = self.is_told || self.last_failed;
        match has_failed {
            true if self.failing >= self.targets.max(1) => tests(self.failed),
            true => State::Failed(What::Tests(None)),
            false if self.ran == 0 => State::Nothing,
            false => State::Ok,
        }
    }
}

#[derive(Default)]
pub struct Reader {
    ends: Vec<End>,
    cargo: Cargo,
    is_broken: bool,
    unittest: Option<usize>,
    packages: HashMap<String, (State, usize)>,
    dlls: HashMap<String, (usize, usize)>,
    sum: usize,
    fails: bool,
    hides_cargo: bool,
}

pub struct Ends {
    pub all: Vec<End>,
    pub hides_cargo: bool,
}

impl Reader {
    pub fn read(text: &str) -> Ends {
        let mut reader = Self::default();
        let mut last = 0;
        for (line, text) in text.lines().enumerate() {
            let text = text.trim_end();
            for index in ANY.matches(text) {
                let (sign, pattern) = &FORMS[index];
                let found = pattern.captures(text).expect("it has matched");
                reader.take(*sign, &found, line);
            }
            last = line;
        }
        reader.end_cargo(last);
        reader.ends.sort_by_key(|end| end.line);
        Ends {
            all: reader.ends,
            hides_cargo: reader.hides_cargo,
        }
    }

    fn push(&mut self, kind: Kind, line: usize, state: State) {
        self.ends.push(End { kind, line, state });
    }

    fn last(&mut self, kind: Kind) -> Option<&mut End> {
        self.ends.iter_mut().rev().find(|end| end.kind == kind)
    }

    fn change(&mut self, kind: Kind, line: usize, state: State) {
        match self.last(kind) {
            Some(last) if last.line < line => (last.line, last.state) = (line, state),
            _ => self.push(kind, line, state),
        }
    }

    fn only(&mut self, kind: Kind, line: usize, state: State) {
        self.ends.retain(|end| end.kind != kind);
        self.push(kind, line, state);
    }

    fn take(&mut self, sign: Sign, found: &Captures, line: usize) {
        let text = |group: usize| found.get(group).map_or("", |found| found.as_str());
        let number = |group| number(found, group);
        match sign {
            Sign::Pytest => {
                let (failed, errors) = (
                    count(text(1), &["failed"]),
                    count(text(1), &["error", "errors"]),
                );
                let known = [
                    "passed",
                    "failed",
                    "skipped",
                    "deselected",
                    "xfailed",
                    "xpassed",
                ];
                let is_it = count(text(1), &known) + errors > 0 || text(1) == "no tests ran";
                let ran = count(text(1), &["passed", "xfailed", "xpassed"]);
                let state = match (failed, errors) {
                    (0, 1..) => State::Failed(What::Tests(None)),
                    (failed, errors) => state_of(failed + errors, ran),
                };
                if is_it {
                    self.push(Kind::Pytest, line, state);
                }
            }
            Sign::Ran => self.unittest = Some(number(1)),
            Sign::Result => {
                let ran = self.unittest.take();
                let of = |name: &str| -> usize {
                    let parts = text(2).split(", ");
                    let counts =
                        parts.filter_map(|part| part.strip_prefix(name)?.strip_prefix('='));
                    counts.filter_map(|count| count.parse::<usize>().ok()).sum()
                };
                let failed = of("failures") + of("errors") + of("unexpected successes");
                match (text(1), ran) {
                    ("FAILED", _) if failed > 0 => self.push(Kind::Unittest, line, tests(failed)),
                    ("OK" | "NO TESTS RAN", Some(ran)) => {
                        let ran = ran.saturating_sub(of("skipped"));
                        self.push(Kind::Unittest, line, state_of(0, ran));
                    }
                    _ => {}
                }
            }
            Sign::Cargo
            | Sign::CargoTold
            | Sign::CargoTargets
            | Sign::CargoBroken
            | Sign::CargoFinished
            | Sign::CargoRunning => self.take_cargo(sign, found, line),
            Sign::Nextest => {
                let failed = count(text(2), &["failed", "timed out", "exec failed"]);
                self.push(Kind::Nextest, line, state_of(failed, number(1)));
            }
            Sign::GoPackage => {
                let state = match (text(1), text(3)) {
                    ("ok", rest) if rest.contains("[no tests to run]") => State::Nothing,
                    ("ok", _) => State::Ok,
                    (_, rest) if rest.contains(" failed]") => State::Failed(What::Build),
                    _ => State::Failed(What::Tests(None)),
                };
                self.take_go(text(2), state, line);
            }
            Sign::GoEmpty => self.take_go(text(1), State::Nothing, line),
            Sign::GoFailed if self.packages.is_empty() => {
                self.only(Kind::Go, line, State::Failed(What::Tests(None)));
            }
            Sign::GoFailed => {}
            Sign::JestSuites => self.fails = count(text(1), &["failed"]) > 0,
            Sign::JestTests => {
                let ran = count(text(1), &["passed"]);
                let state = match count(text(1), &["failed"]) {
                    0 if std::mem::take(&mut self.fails) => State::Failed(What::Tests(None)),
                    failed => state_of(failed, ran),
                };
                self.fails = false;
                self.push(Kind::Jest, line, state);
            }
            Sign::JestNothing => self.push(Kind::Jest, line, State::Nothing),
            Sign::VitestFiles => {
                let state = match count(text(1), &["failed"]) {
                    0 => State::Ok,
                    _ => State::Failed(What::Tests(None)),
                };
                self.push(Kind::Vitest, line, state);
            }
            Sign::VitestTests => {
                let ran = count(text(1), &["passed", "expected"]);
                let has_failed = self
                    .last(Kind::Vitest)
                    .is_some_and(|last| matches!(last.state, State::Failed(_)));
                let state = match count(text(1), &["failed"]) {
                    0 if has_failed => State::Failed(What::Tests(None)),
                    failed => state_of(failed, ran),
                };
                self.change(Kind::Vitest, line, state);
            }
            Sign::VitestErrors => {
                let state = match self.last(Kind::Vitest).map(|last| last.state) {
                    Some(state @ State::Failed(_)) => state,
                    _ => State::Failed(What::Tests(None)),
                };
                self.change(Kind::Vitest, line, state);
            }
            Sign::VitestNothing => self.push(Kind::Vitest, line, State::Nothing),
            Sign::Passing => self.push(Kind::Mocha, line, state_of(0, number(1))),
            Sign::Failing => self.change(Kind::Mocha, line, tests(number(1))),
            Sign::NodeTests => self.push(Kind::Node, line, state_of(0, number(1))),
            Sign::NodeCount if number(2) > 0 => {
                let before = match self.last(Kind::Node).map(|last| last.state) {
                    Some(State::Failed(What::Tests(Some(failed)))) if text(1) == "cancelled" => {
                        failed
                    }
                    _ => 0,
                };
                self.change(Kind::Node, line, tests(before + number(2)));
            }
            Sign::NodeCount => {}
            Sign::BunFailed => self.sum = number(1),
            Sign::BunRan => {
                let failed = std::mem::take(&mut self.sum);
                self.push(Kind::Bun, line, state_of(failed, number(1)));
            }
            Sign::Deno => self.push(Kind::Deno, line, state_of(number(3), number(2))),
            Sign::PlaywrightStart => self.push(Kind::Playwright, line, State::Ok),
            Sign::PlaywrightFailed => self.change(Kind::Playwright, line, tests(number(1))),
            Sign::Counted => {
                let failed = count(text(1), &["failure", "failures", "error", "errors"]);
                self.push(Kind::Counted, line, state_of(failed, number(2)));
            }
            Sign::PhpunitOk => self.push(Kind::Phpunit, line, state_of(0, number(1))),
            Sign::PhpunitTests => {
                let of = |name: &str| -> usize {
                    let count = text(2).split(", ").find_map(|part| part.strip_prefix(name));
                    count.and_then(|count| count.parse().ok()).unwrap_or(0)
                };
                let failed = of("Failures: ") + of("Errors: ");
                self.push(Kind::Phpunit, line, state_of(failed, number(1)));
            }
            Sign::PhpunitNothing => self.push(Kind::Phpunit, line, State::Nothing),
            Sign::Ctest => self.push(Kind::Ctest, line, state_of(number(1), 1)),
            Sign::CtestNothing => self.push(Kind::Ctest, line, State::Nothing),
            Sign::Gtest => self.push(Kind::Gtest, line, state_of(0, number(1))),
            Sign::GtestFailed => self.change(Kind::Gtest, line, tests(number(1))),
            Sign::Dotnet => {
                let (failed, passed) = (number(1), number(2));
                self.dlls.insert(text(3).to_owned(), (failed, passed));
                let failed = self.dlls.values().map(|(failed, _)| failed).sum();
                let passed: usize = self.dlls.values().map(|(_, passed)| passed).sum();
                self.only(Kind::Dotnet, line, state_of(failed, passed));
            }
            Sign::DotnetAll => self.push(Kind::Dotnet, line, state_of(number(2), number(1))),
            Sign::Xctest => self.push(Kind::Xctest, line, state_of(number(2), number(1))),
            Sign::Swift => {
                let state = match text(2) {
                    "failed" => State::Failed(What::Tests(None)),
                    _ => state_of(0, number(1)),
                };
                self.push(Kind::Swift, line, state);
            }
            Sign::Xcode => {
                let state = match (text(1), text(2)) {
                    (_, "SUCCEEDED") => State::Ok,
                    ("BUILD", _) => State::Failed(What::Build),
                    _ => State::Failed(What::Tests(None)),
                };
                self.push(Kind::Xcode, line, state);
            }
            Sign::GradleTests => self.sum += number(1),
            Sign::MavenTests => self.sum += number(1) + number(2),
            Sign::GradleEnd | Sign::MavenEnd => {
                let kind = match sign {
                    Sign::GradleEnd => Kind::Gradle,
                    _ => Kind::Maven,
                };
                let state = match (text(1), std::mem::take(&mut self.sum)) {
                    ("SUCCESSFUL" | "SUCCESS", _) => State::Ok,
                    (_, 0) => State::Failed(What::Build),
                    (_, failed) => tests(failed),
                };
                self.push(kind, line, state);
            }
            Sign::MavenBroken if self.last(Kind::Maven).is_none() => {
                let state = match std::mem::take(&mut self.sum) {
                    0 => State::Failed(What::Build),
                    failed => tests(failed),
                };
                self.push(Kind::Maven, line, state);
            }
            Sign::MavenBroken => {}
            Sign::Tsc => self.only(Kind::Tsc, line, State::Failed(What::Build)),
            Sign::Make => self.push(Kind::Make, line, State::Failed(What::Make)),
        }
    }

    fn take_go(&mut self, package: &str, state: State, line: usize) {
        self.packages.insert(package.to_owned(), (state, line));
        let states: HashSet<_> = self
            .packages
            .values()
            .map(|(state, _)| kind_of(*state))
            .collect();
        let state = match () {
            () if states.contains(&"tests") => State::Failed(What::Tests(None)),
            () if states.contains(&"build") => State::Failed(What::Build),
            () if states.contains(&"ok") => State::Ok,
            () => State::Nothing,
        };
        self.only(Kind::Go, line, state);
    }

    fn take_cargo(&mut self, sign: Sign, found: &Captures, line: usize) {
        match sign {
            Sign::CargoFinished => {
                self.end_cargo(line);
                self.push(Kind::CargoBuild, line, State::Ok);
                self.is_broken = false;
            }
            Sign::CargoBroken => {
                if !std::mem::replace(&mut self.is_broken, true) {
                    self.push(Kind::CargoBuild, line, State::Failed(What::Build));
                }
            }
            Sign::CargoRunning => self.cargo.running += 1,
            Sign::CargoTold | Sign::CargoTargets => {
                self.cargo.is_told = true;
                self.cargo.was_told_after |= self.cargo.failing > 0;
                self.cargo.targets = number(found, 1).max(self.cargo.targets);
                self.cargo.line = line;
            }
            _ => {
                let is_again = self.cargo.was_told_after && self.cargo.running == 0;
                if is_again {
                    self.end_cargo(line);
                }
                let has_failed = &found[1] == "FAILED";
                let cargo = &mut self.cargo;
                cargo.results += 1;
                cargo.failed += number(found, 3);
                cargo.failing += usize::from(has_failed);
                cargo.ran += number(found, 2) + number(found, 3) + number(found, 4);
                cargo.last_failed = has_failed;
                cargo.line = line;
            }
        }
    }

    fn end_cargo(&mut self, line: usize) {
        let cargo = std::mem::take(&mut self.cargo);
        self.hides_cargo |= cargo.running > 0 && cargo.running != cargo.results;
        if !cargo.is_empty() {
            self.push(Kind::Cargo, cargo.line.min(line), cargo.state());
        }
    }
}

fn kind_of(state: State) -> &'static str {
    match state {
        State::Ok => "ok",
        State::Nothing => "nothing",
        State::Failed(What::Build) => "build",
        State::Failed(_) => "tests",
    }
}
