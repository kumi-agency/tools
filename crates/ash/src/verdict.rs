mod reader;
mod runners;

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::cmdline::Script;
use crate::fold::{self, plural};
use reader::{End, Ends, Kind, Reader, State, What};
pub use runners::{Runner, Watched, is_within};

const MAX_LOG: u64 = 8 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    pub has_failed: bool,
    pub text: String,
}

static ALL_WELL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:.*\b(?:all|every\w*)\b.*\b(?:pass|passed|ok|good|succeeded|green)\b.*|ok|pass|passed|.*\bsuccess(?:ful|fully)?\b.*)$",
    )
    .expect("the pattern is valid")
});

pub fn of(script: &Script, log: &Path) -> Option<Mismatch> {
    let watched = Watched::of(script);
    let has_tests = |runner: &Runner| runner.can_hide || runner.runs_tests;
    if !watched.runners.iter().any(has_tests) {
        return None;
    }
    let (text, is_cut) = fold::plain_end(log, MAX_LOG).ok()?;
    watched.judge(&text, is_cut)
}

impl Watched {
    pub fn judge(&self, text: &str, is_cut: bool) -> Option<Mismatch> {
        let ends = Reader::read(text);
        let failed = self.hidden_failure(&ends.all, text).map(|what| Mismatch {
            has_failed: true,
            text: match what {
                What::Tests(Some(count)) => format!("{} failed", plural(count, "test")),
                What::Tests(None) => "tests failed".to_owned(),
                What::Build => "the build failed".to_owned(),
                What::Make => "make failed".to_owned(),
            },
        });
        let nothing = || Mismatch {
            has_failed: false,
            text: "0 tests ran".to_owned(),
        };
        let ran_nothing = || !is_cut && !self.prints_others && self.ran_nothing(&ends);
        failed.or_else(|| ran_nothing().then(nothing))
    }

    fn hidden_failure(&self, ends: &[End], text: &str) -> Option<What> {
        let mut kinds: Vec<Kind> = Vec::new();
        for kind in self.runners.iter().flat_map(|runner| &runner.kinds) {
            if !kinds.contains(kind) {
                kinds.push(*kind);
            }
        }
        let direct = kinds
            .into_iter()
            .find_map(|kind| self.failure_of(kind, ends));
        direct.or_else(|| self.failure_of_wrapper(ends, text))
    }

    fn failure_of(&self, kind: Kind, ends: &[End]) -> Option<What> {
        let runners = self
            .runners
            .iter()
            .filter(|runner| runner.kinds.contains(&kind));
        let runners: Vec<&Runner> = runners.collect();
        let ends: Vec<&End> = ends.iter().filter(|end| end.kind == kind).collect();
        let is_hidden = runners.iter().any(|runner| runner.can_hide);
        if !is_hidden || self.prints_others && ends.len() > runners.len() {
            return None;
        }
        let has_wrapper = self.runners.iter().any(|runner| runner.is_wrapper);
        let are_known = self.is_clear && (!has_wrapper || kind == Kind::Make);
        let is_repeated = |at: usize| {
            let later = &runners[at + 1..];
            later
                .iter()
                .any(|later| later.is_fallback || !runners[at].is_another_than(later))
        };
        let (last, earlier) = ends.split_last()?;
        if let State::Failed(what) = last.state {
            let may_be_followed = kind.can_be_silent() && ends.len() < runners.len()
                || kind.can_be_silent() && !self.is_clear && runners.len() > 1;
            let is_followed =
                may_be_followed && (!are_known || (0..runners.len()).any(is_repeated));
            return (!is_followed).then_some(what);
        }
        if !are_known || ends.len() != runners.len() {
            return None;
        }
        let failed = earlier.iter().enumerate();
        let mut failed = failed.filter_map(|(at, end)| match end.state {
            State::Failed(what) if !is_repeated(at) => Some(what),
            _ => None,
        });
        failed.next_back()
    }

    fn failure_of_wrapper(&self, ends: &[End], text: &str) -> Option<What> {
        let mut runners = self.runners.iter();
        if self.prints_others || !runners.any(|runner| runner.is_wrapper) {
            return None;
        }
        let last = ends.iter().rfind(|end| !end.kind.is_only_direct())?;
        let State::Failed(what) = last.state else {
            return None;
        };
        let mut later = text.lines().skip(last.line + 1);
        (!later.any(|line| ALL_WELL.is_match(line.trim()))).then_some(what)
    }

    fn ran_nothing(&self, ends: &Ends) -> bool {
        let tests = self.runners.iter().filter(|runner| runner.runs_tests);
        let (wrappers, direct): (Vec<&Runner>, Vec<&Runner>) =
            tests.partition(|runner| runner.is_wrapper);
        let is_of_tests = |kind: Kind| !kind.can_be_silent();
        let found = ends.all.iter().filter(|end| is_of_tests(end.kind));
        let found: Vec<&End> = found.collect();
        let is_whole = |end: &&End| {
            let of_kind = direct
                .iter()
                .filter(|runner| runner.kinds.contains(&end.kind));
            let is_known = !wrappers.is_empty() || of_kind.clone().next().is_some();
            let has_all = match end.kind {
                Kind::Cargo if ends.hides_cargo => false,
                kind if kind.has_several_results() => {
                    (wrappers.is_empty() || kind == Kind::Cargo)
                        && of_kind.clone().all(|runner| !runner.is_filtered)
                }
                _ => true,
            };
            is_known && has_all && end.state == State::Nothing
        };
        !found.is_empty()
            && found.len() >= direct.len()
            && !self.runners.is_empty()
            && found.iter().all(is_whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Text;

    const BAD: &str = "1 failed, 3 passed in 0.10s\n";
    const GOOD: &str = "4 passed in 0.10s\n";

    fn judged(script: &Script, log: &str) -> Option<String> {
        let found = Watched::of(script).judge(log, false);
        found.map(|found| found.text)
    }

    fn shell(line: &str, log: &str) -> Option<String> {
        judged(&Script::from_shell(&Text::from(line)), log)
    }

    #[cfg(unix)]
    #[test]
    fn a_runner_whose_exit_code_arrives_is_believed() {
        for line in [
            "pytest",
            "python3 -m pytest -q",
            "cd a && pytest",
            "timeout 60 uv run pytest",
            "pytest | tail -n 3",
            "sh -c 'cd a && pytest'",
            "pytest && echo done",
        ] {
            let script = Script::parse(line);
            let script = script.unwrap_or_else(|_| Script::from_shell(&line.into()));
            assert_eq!(judged(&script, BAD), None, "{line}");
        }
    }

    #[test]
    fn a_runner_whose_exit_code_is_lost_is_judged_by_its_last_line() {
        for line in [
            "pytest | tail -n 3",
            "pytest 2>&1 | grep -v warning | tail",
            "pytest; echo done",
            "pytest || true",
            "cd a && timeout 60 uv run pytest | tail",
            "pytest > out.txt 2>&1; tail -n 5 out.txt",
            "pytest | tee out.txt; grep failed out.txt",
            "for f in a b; do pytest $f; done",
            "(cd a && python3 -m pytest) | tail",
            "if pytest; then echo a; else echo b; fi",
            "sh -c 'pytest | tail'",
            "make test",
            "make -i check | tail",
            "npm test",
            "npm run test:unit | tail; git status --short",
            "./run-tests.sh",
            "sh tests/all.sh",
            "docker compose run web pytest | tail",
            "arc run -n linux -- pytest | tail",
            "cat a.py; pytest | tail",
        ] {
            assert_eq!(shell(line, BAD).as_deref(), Some("1 test failed"), "{line}");
            assert_eq!(shell(line, GOOD), None, "{line}");
            let again = [BAD, GOOD].concat();
            assert_eq!(shell(line, &again), None, "{line}");
        }
    }

    #[test]
    fn what_only_prints_such_a_line_has_not_failed() {
        for line in [
            "cat test.log",
            "grep -r failed . | head",
            "git log -p | head -n 50",
            "git diff; git show",
            "ash log 3 | tail",
            "ard read test.log; echo done",
            "tail -n 3 pytest.log",
            "echo '1 failed in 0.1s'; echo done",
            "cargo build | tail; cat old.log",
            "make build; cat old.log",
            "python3 report.py; echo done",
            "./show-latest; echo done",
            "make show-log | tail",
            "cargo test | tail",
            "npx jest | tail",
            "pip install pytest | tail",
        ] {
            assert_eq!(shell(line, BAD), None, "{line}");
        }
        let both = [GOOD, BAD].concat();
        assert_eq!(shell("pytest | tail; cat old.log", &both), None);
        assert_eq!(
            shell("pytest | tail", "  1 failed in 0.1s\nE 1 failed in 0.1s\n"),
            None
        );
    }

    #[test]
    fn of_two_runners_the_first_one_counts_if_the_second_is_no_repetition() {
        let both = [BAD, GOOD].concat();
        for line in [
            "pytest a; pytest b | tail",
            "pytest tests/a.py | tail; pytest tests/b.py | tail",
            "pytest -k a | tail; pytest -k b",
            "cd x && pytest a; cd ../y && pytest b",
        ] {
            let expected = cfg!(unix).then(|| "1 test failed".to_owned());
            assert_eq!(shell(line, &both), expected, "{line}");
        }
        for line in [
            "pytest a | tail; pytest a | tail",
            "pytest a || pytest b",
            "pytest | tail; pytest --lf",
            "pytest a | tail; pytest",
            "pytest a | tail; pytest a/b.py::test_c",
            "pytest tests/a.py | tail; pytest -x ./tests",
            "pytest a | tail; make test",
            "for f in a b; do pytest $f; done",
            "pytest a | tail; pytest b | tail; pytest c",
        ] {
            assert_eq!(shell(line, &both), None, "{line}");
        }
        let cargo = "error: could not compile `a` (lib) due to 1 previous error\n\
                     test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
        let script = Script::parse("cargo build; cargo test").unwrap();
        assert_eq!(judged(&script, cargo).as_deref(), Some("the build failed"));
    }

    #[test]
    fn a_build_that_may_have_been_repeated_in_silence_has_not_failed() {
        let cargo = "error: could not compile `a` (lib) due to 1 previous error\n";
        let tsc = "a.ts(1,2): error TS2322: Type 'string' is not assignable to type 'number'.\n";
        for (line, log) in [
            ("cargo build -q || cargo build -q --all-features", cargo),
            (
                "for f in a b; do cargo build -q --features $f || cargo build -q; done",
                cargo,
            ),
            ("npx tsc || npx tsc -p other", tsc),
            ("npm run build | tail", tsc),
        ] {
            assert_eq!(shell(line, log), None, "{line}");
        }
        for (line, log) in [
            ("cargo build -q 2>&1 | tail", cargo),
            ("cargo clippy | tail; git status", cargo),
            ("make all | tail", cargo),
            ("npx tsc --noEmit | head -n 20", tsc),
            ("npx tsc -p a | head; npx tsc -p b | head", tsc),
            ("gradle build | tail", "BUILD FAILED in 3s\n"),
            ("mvn -q package | tail", "[INFO] BUILD FAILURE\n"),
        ] {
            let is_known = cfg!(unix) || !line.contains("-p b");
            let expected = is_known.then(|| "the build failed".to_owned());
            assert_eq!(shell(line, log), expected, "{line}");
        }
    }

    #[test]
    fn the_summaries_of_other_runners_are_known() {
        for (line, log, expected) in [
            (
                "rspec | tail",
                "3 examples, 1 failure, 1 pending\n",
                "1 test failed",
            ),
            ("bundle exec rspec | tail", "3 examples, 0 failures\n", ""),
            (
                "vendor/bin/phpunit | tail",
                "Tests: 3, Assertions: 3, Failures: 1.\n",
                "1 test failed",
            ),
            (
                "vendor/bin/phpunit | tail",
                "OK (3 tests, 3 assertions)\n",
                "",
            ),
            (
                "vendor/bin/phpunit | tail",
                "No tests executed!\n",
                "0 tests ran",
            ),
            (
                "dotnet test | tail",
                "Failed!  - Failed:     1, Passed:     2, Skipped:     0, Total:     3, Duration: 9 ms - \
                 a.dll (net8.0)\n\
                 Passed!  - Failed:     0, Passed:     2, Skipped:     0, Total:     2, Duration: 9 ms - \
                 b.dll (net8.0)\n",
                "1 test failed",
            ),
            (
                "swift test | tail",
                "\t Executed 3 tests, with 1 failure (0 unexpected) in 0.001 (0.002) seconds\n",
                "1 test failed",
            ),
            (
                "swift test | tail",
                "✘ Test run with 2 tests failed after 0.002 seconds with 1 issue.\n",
                "tests failed",
            ),
            (
                "swift test",
                "\t Executed 0 tests, with 0 failures (0 unexpected) in 0.001 (0.002) seconds\n\
                 ✔ Test run with 2 tests passed after 0.002 seconds.\n",
                "",
            ),
            (
                "xcodebuild test | tail",
                "** TEST FAILED **\n",
                "tests failed",
            ),
            (
                "./build/a_test | tail",
                "[==========] 3 tests from 1 test suite ran. (0 ms total)\n[  PASSED  ] 2 tests.\n\
                 [  FAILED  ] 1 test, listed below:\n[  FAILED  ] A.B\n\n 1 FAILED TEST\n",
                "1 test failed",
            ),
            (
                "mvn test | tail",
                "[ERROR] Tests run: 4, Failures: 1, Errors: 1, Skipped: 0\n[INFO] BUILD FAILURE\n",
                "2 tests failed",
            ),
            (
                "mvn test -Dmaven.test.failure.ignore | tail",
                "[WARNING] Tests run: 4, Failures: 1, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS\n",
                "",
            ),
            (
                "mvn test | tail",
                "[WARNING] Tests run: 4, Failures: 0, Errors: 0, Skipped: 0, Flakes: 1\n\
                 [INFO] BUILD SUCCESS\n",
                "",
            ),
        ] {
            let found = shell(line, log).unwrap_or_default();
            assert_eq!(found, expected, "{line}: {log}");
        }
    }

    #[test]
    fn a_script_that_is_content_in_the_end_has_not_failed() {
        for end in [
            "All checks passed!",
            "BUILD SUCCESSFUL in 3s",
            "ok",
            "Everything is OK",
        ] {
            let log = format!("{BAD}{end}\n");
            assert_eq!(shell("./test.sh", &log), None, "{end}");
            assert!(shell("pytest | cat; ./x", &log).is_some(), "{end}");
        }
    }

    #[test]
    fn no_test_ran_only_if_that_is_sure() {
        let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n";
        let some = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out\n";
        let own = "     Running tests/own.rs (target/debug/deps/own-1)\nall fine\n";
        let go = "ok  \tx/a\t0.1s [no tests to run]\n?   \tx/b\t[no test files]\n";
        for (line, log) in [
            ("cargo test x", none.to_owned()),
            ("cd a && cargo test x", [none, none].concat()),
            ("go test -run X ./...", go.to_owned()),
            ("pytest -k x | tail", "9 deselected in 0.1s\n".to_owned()),
            ("pytest x | tail", "no tests ran in 0.1s\n".to_owned()),
            ("pytest x | tail", "3 skipped in 0.1s\n".to_owned()),
            ("npm test", "  0 passing (1ms)\n".to_owned()),
        ] {
            assert_eq!(shell(line, &log).as_deref(), Some("0 tests ran"), "{line}");
        }
        for (line, log) in [
            ("cargo test x", [none, some].concat()),
            ("cargo test | tail -n 3", none.to_owned()),
            ("cargo test > log; tail -n 3 log", none.to_owned()),
            ("cargo test", ["   Doc-tests a\n", none, own].concat()),
            ("cargo bench", none.to_owned()),
            ("cat log", none.to_owned()),
            ("go test ./... | tail -n 1", go.to_owned()),
            ("go test ./...", format!("{go}ok  \tx/c\t0.1s\n")),
            (
                "cargo test > /dev/null; pytest x | tail",
                "no tests ran in 0.1s\n".to_owned(),
            ),
            ("npm run build", "done\n".to_owned()),
            ("arc run -n linux -- go test ./...", go.to_owned()),
        ] {
            assert_eq!(shell(line, &log), None, "{line}");
        }
    }
}
