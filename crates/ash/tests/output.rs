mod common;

use std::path::Path;
use std::process::Command;

use ard::config::{Config, OnInvalid, Overrides};
use common::{Workspace, finish};
use serde_json::{Value, json};

fn length(text: &str) -> usize {
    text.chars().count()
}

fn noisy() -> String {
    let mut text = String::new();
    for n in 0..900 {
        text += &format!("\u{1b}[32m   Compiling\u{1b}[0m crate-{n} v1.0.{n} (漢字)\r\n");
        for percent in [10, 50, 100] {
            text += &format!("\r\u{1b}[2K{percent}%");
        }
        text += "\n";
    }
    text
}

#[test]
fn a_long_noisy_output_is_cut_and_its_log_is_whole() {
    let workspace = Workspace::new();
    let text = noisy();
    assert!(length(&text) > 50_000);
    let file = workspace.put("noise", &text);
    for (run, code) in [(1, "0"), (2, "1")] {
        let output = workspace.aid(&["print", &file, code]);
        assert_eq!(output.exit.to_string(), code);
        assert!(length(&output.out) <= 8000, "{}", length(&output.out));
        assert!(
            !output.out.contains(['\u{1b}', '\r', '\u{FFFD}']),
            "{}",
            output.out
        );
        assert!(!output.out.contains("10%") && output.out.contains("\n100%\n"));
        assert!(output.out.contains("[ash] No error line") == (code == "1"));
        assert!(
            output.out.ends_with(&format!("Full log: ash log {run}\n")),
            "{}",
            output.out
        );
        assert_eq!(workspace.log(run), text.as_bytes());
    }
    for max in [60, 200, 500, 1000] {
        for code in ["0", "1"] {
            let max_chars = max.to_string();
            let args = [
                "run",
                "--max-chars",
                &max_chars,
                "--",
                "aid",
                "print",
                &file,
                code,
            ];
            let output = workspace.run(&args);
            assert!(length(&output.out) <= max, "{max}: {}", output.out);
            assert!(output.out.starts_with('['), "{}", output.out);
        }
        let mut command = workspace.command(&["run", "--", "aid", "print", &file]);
        command.env("ASH_MAX_CHARS", max.to_string());
        assert!(length(&finish(command, "").out) <= max);
    }
}

#[cfg(unix)]
#[test]
fn a_command_cannot_empty_its_own_log() {
    let workspace = Workspace::new();
    let text = "echo before; echo again > /dev/stderr; echo more > /dev/stdout; echo after";
    let output = workspace.run(&["run", "--shell", text]);
    assert_eq!(output.body(), "before\nagain\nmore\nafter\n", "{output:?}");
    assert_eq!(workspace.log(1), b"before\nagain\nmore\nafter\n");
}

const ERROR: &str = "error[E0308]: mismatched types\n  --> src/a.rs:3:5\n   |\n3  |     x\n   |     ^ expected `u8`, found `&str`\n";

fn with_error_in_the_middle() -> String {
    let steps = |from, to| -> String {
        (from..to)
            .map(|n| format!("step {n} is done, and so is the next\n"))
            .collect()
    };
    steps(0, 1500) + ERROR + "\n" + &steps(1500, 3000)
}

#[test]
fn the_only_error_is_found_in_the_middle() {
    let workspace = Workspace::new();
    let file = workspace.put("log", with_error_in_the_middle());
    let output = workspace.aid(&["print", &file, "1"]);
    assert_eq!(output.exit, 1);
    assert!(output.out.contains(ERROR), "{}", output.out);
    assert!(output.out.contains("\nstep 2999 is done"));
    assert!(!output.out.contains("\nstep 100 is done"));
    assert!(length(&output.out) < 1500, "{}", output.out);
    assert!(
        output
            .out
            .contains("[ash] 1 error line recognised, all shown. Full log: ash log 1\n")
    );
}

#[test]
fn errors_are_the_same_as_those_of_ard() {
    let workspace = Workspace::new();
    let mut text = with_error_in_the_middle();
    for n in 0..200 {
        text += &format!("step {n}\nthread 'case_{n}' panicked at src/x.rs:{n}:1:\nleft: {n}\n");
    }
    text += "make: *** [all] Error 2\nrequest rejected\n";
    let file = workspace.put("log", &text);
    for max in [2000, 8000, 40_000] {
        let max_chars = max.to_string();
        let args = [
            "run",
            "--json",
            "--max-chars",
            &max_chars,
            "--max-total-chars",
            "99999",
        ];
        let args = [&args[..], &["--", "aid", "print", &file, "1"]].concat();
        let json = workspace.run(&args).json();
        let result = &json["data"]["results"][0];

        let limits = Overrides {
            max_chars: Some(max.try_into().unwrap()),
            no_line_numbers: true,
            ..Overrides::default()
        };
        let config = Config::resolve(&limits, OnInvalid::Reject, |_| None).unwrap();
        let digest = ard::digest::read_file(Path::new(&file), &config).unwrap();
        let ard: Value = serde_json::to_value(digest.to_envelope(None, &limits)).unwrap();
        assert_eq!(result["error_lines"], ard["data"]["error_lines"]);
        let is_error = |line: &&Value| line["error"] == true;
        let errors: Vec<&str> = ard["data"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(is_error)
            .map(|line| line["text"].as_str().unwrap())
            .collect();
        let shown = result["output"].as_str().unwrap();
        let missing = errors
            .iter()
            .filter(|error| !shown.contains(**error))
            .count();
        assert!(
            errors.len() > 10 && missing <= 2,
            "{max}: {missing} of {}",
            errors.len()
        );
        let count = result["error_lines_shown"].as_u64().unwrap() as usize;
        assert!(count + 2 >= errors.len(), "{count}");
    }
}

fn cargo_failures(count: usize) -> String {
    let mut text = format!("running {} tests\n", 2 * count);
    for n in 0..count {
        text += &format!("test tests::good_{n} ... ok\ntest tests::bad_{n} ... FAILED\n");
    }
    text += "\nfailures:\n\n";
    for n in 0..count {
        text += &format!(
            "---- tests::bad_{n} stdout ----\nthread 'tests::bad_{n}' panicked at src/lib.rs:{n}:9:\n\
             assertion `left == right` failed: {}\n  left: {n}\n right: 0\n\n",
            "a reason that takes some room, ".repeat(5)
        );
    }
    text += "\nfailures:\n";
    (0..count).for_each(|n| text += &format!("    tests::bad_{n}\n"));
    text + &format!("\ntest result: FAILED. {count} passed; {count} failed; 0 ignored\n")
}

fn gradle_failures(count: usize) -> String {
    let mut text = "> Task :compileJava\n> Task :test FAILED\n\n".to_owned();
    for n in 0..count {
        text += &format!(
            "CalcTest > adds{n}() FAILED\n    org.opentest4j.AssertionFailedError: expected: <{n}> \
             but was: <0>{}\n        at app//CalcTest.adds{n}(CalcTest.java:{n})\n\n",
            " because of something".repeat(8)
        );
    }
    text + &format!(
        "{0} tests completed, {count} failed\n\nFAILURE: Build failed with an exception.\n",
        2 * count
    )
}

#[test]
fn every_failed_test_is_named() {
    let workspace = Workspace::new();
    for (count, log) in [
        (11, cargo_failures(11)),
        (60, cargo_failures(60)),
        (12, gradle_failures(12)),
        (60, gradle_failures(60)),
    ] {
        let is_cargo = log.starts_with("running");
        let file = workspace.put("log", &log);
        let output = workspace.aid(&["print", &file, "1"]);
        assert!(length(&output.out) <= 8000);
        let lines: Vec<&str> = log.lines().collect();
        for n in 0..count {
            let (name, detail) = match is_cargo {
                true => (format!("tests::bad_{n}"), format!("---- tests::bad_{n} ")),
                false => (format!("CalcTest > adds{n}()"), format!("adds{n}() FAILED")),
            };
            let is_named = |line: &str| {
                let listed = line.split_once(": ").is_some_and(|(at, listed)| {
                    let at = at.trim().parse::<usize>();
                    listed == name && at.is_ok_and(|at| lines[at - 1].contains(&detail))
                });
                listed || line.contains(&detail)
            };
            assert!(output.out.lines().any(is_named), "{name}: {}", output.out);
        }
        let reason = if is_cargo {
            "right: 0"
        } else {
            "expected: <0>"
        };
        assert!(output.out.contains(reason), "{}", output.out);
    }

    let file = workspace.put("log", cargo_failures(900));
    let output = workspace.aid(&["print", &file, "1"]);
    let (_, hint) = output.out.rsplit_once("Not listed: ").unwrap();
    let (missing, rest) = hint.split_once(" more failed tests, see ash ").unwrap();
    let missing: usize = missing.parse().unwrap();
    let is_listed = |line: &&str| line.trim_start().starts_with(|c: char| c.is_ascii_digit());
    let has_details = |line: &&str| line.starts_with("---- tests::bad_");
    let count = |of: &dyn Fn(&&str) -> bool| output.out.lines().filter(of).count();
    assert_eq!(count(&is_listed) + count(&has_details) + missing, 900);
    let next: Vec<&str> = rest.split(". ").next().unwrap().split(' ').collect();
    let all = workspace.run(&next).out;
    let is_named = |n| {
        let forms = [format!("tests::bad_{n}\n"), format!("---- tests::bad_{n} ")];
        forms.iter().any(|form| all.contains(form))
    };
    assert!((0..900).all(is_named), "{all}");
    let json = workspace.run(&["run", "--json", "--", "aid", "print", &file, "1"]);
    let result = &json.json()["data"]["results"][0];
    assert_eq!(result["failed_tests"], 900);
    assert!(result["failed_tests_unlisted"].as_u64().unwrap() > 0);
}

#[test]
fn every_failed_test_says_why() {
    let workspace = Workspace::new();
    for (tool, tests) in [
        ("go", &["TestTfail0", "TestTfail1", "TestTfailSub/a_b"][..]),
        (
            "testunit",
            &["test_tfail_0", "test_tfail_1", "test_tfail_err"],
        ),
        ("bun", &["tfail 0 now", "tfail 1 now"]),
        ("ctest", &["tfail_0", "tfail_1"]),
        ("node", &["tfail 0 now", "tfail 1 now", "tfail inner"]),
        (
            "jest",
            &["tfail 0 now", "tfail 1 now", "tfail in group", "tfail obj"],
        ),
    ] {
        let file = format!(
            "{}/tests/logs/details-{tool}.txt",
            env!("CARGO_MANIFEST_DIR")
        );
        let log = std::fs::read_to_string(file).unwrap();
        let other = (100..200).map(|n| format!("one more line that says nothing, number {n}\n"));
        let other: String = other.collect();
        let file = workspace.put("log", other.clone() + &log + &other);
        let output = workspace.run(&["run", "--full", "--", "aid", "print", &file, "1"]);
        assert!(output.out.contains("left out]"), "{tool}: {}", output.out);
        for test in tests {
            assert!(output.out.contains(test), "{tool}, {test}: {}", output.out);
        }
        let reasons = log.split(|c: char| !c.is_alphanumeric() && c != '_');
        for reason in reasons.filter(|word| word.starts_with("why_")) {
            assert!(
                output.out.contains(reason),
                "{tool}, {reason}: {}",
                output.out
            );
        }
        assert!(length(&output.out) <= 8000, "{tool}");
    }
}

#[test]
fn failures_in_the_words_of_a_script_are_found() {
    let workspace = Workspace::new();
    let lines = [
        "case_a ... FAIL",
        "[FAIL] case_b",
        "KO case_c",
        "case_d .......... NG",
        "case_e failed",
        "Test case_f failed!",
        "Failed: case_g",
        "case_h: expected 1 but got 2",
        "case_i timed out after 5s",
        "case_j - failed",
        "失败: case_k",
        "テスト失敗 case_l",
    ];
    let line = |number: usize| format!("this one is fine and says so, as does {number}\n");
    let other: String = (100..120).map(line).collect();
    let log: String = lines
        .iter()
        .map(|line| format!("{other}{line}\n"))
        .collect();
    let file = workspace.put("log", log.clone() + &other);
    let output = workspace.aid(&["print", &file, "1"]);
    for line in lines {
        assert!(
            output.out.contains(&format!("{line}\n")),
            "{line}: {}",
            output.out
        );
    }
    assert!(
        output.out.contains("12 error lines recognised, all shown"),
        "{}",
        output.out
    );
    let file = workspace.put(
        "log",
        log.replace("case_e failed", "case_m failed") + &other,
    );
    let output = workspace.aid(&["print", &file, "1"]);
    assert!(
        output.out.contains(": 1 new, 11 unchanged, 1 not seen "),
        "{}",
        output.out
    );

    let fine = "0 failed\nfailed: 0\n12 passed, 0 failed\nfailed: none\nall as expected, we got it\n\
                0 个失败\n失败: 0\ntest_a (t.T.test_a) ... ok\nno test failed\n";
    let file = workspace.put("log", other.repeat(12) + fine + &other);
    let output = workspace.aid(&["print", &file, "1"]);
    assert!(
        output.out.contains("No error line recognised"),
        "{}",
        output.out
    );
}

#[test]
fn a_long_error_is_whole_if_there_is_room() {
    let workspace = Workspace::new();
    let other = "one more line that says nothing\n".repeat(80);
    let error = |chars: usize| format!("AssertionError: {} != the end\n", "x".repeat(chars));
    let shown = |log: &str| {
        let file = workspace.put("log", log);
        workspace
            .run(&["run", "--full", "--", "aid", "print", &file, "1"])
            .out
    };
    let out = shown(&format!("{other}{}{other}", error(3000)));
    assert!(
        out.contains(" != the end\n") && !out.contains(" was cut: "),
        "{out}"
    );
    let out = shown(&format!("{other}{}{other}", error(20_000)));
    assert!(length(&out) <= 8000, "{}", length(&out));
    assert!(out.contains("Line 81 was cut: ash log 2:81. "), "{out}");
    let whole = workspace.run(&["log", "2:81"]).out;
    assert!(whole.contains(&error(20_000)));
}

#[test]
fn tests_that_have_passed_are_counted() {
    let workspace = Workspace::new();
    let log = cargo_failures(20)
        .replace("a reason that takes some room, ", "")
        .replace(
            " ... ok\n",
            " ... ok\ntest tests::also_good ... ok\ntest tests::fine ... ok\n",
        );
    let file = workspace.put("log", log);
    let output = workspace.aid(&["print", &file, "1"]);
    assert!(!output.out.contains(" ... ok"), "{}", output.out);
    assert!(output.out.contains(", 60 passed tests]"), "{}", output.out);
    let passed: String = (0..200)
        .map(|n| format!("test case_{n} ... ok\n"))
        .collect();
    let file = workspace.put("log", passed + "\ntest result: ok. 200 passed\n");
    let output = workspace.aid(&["print", &file, "0"]);
    let expected = "\ntest result: ok. 200 passed\n[ash: 200 tests passed; their output in lines \
                    1-201 is left out]\n[ash] Full log: ash log 2\n";
    assert!(output.out.ends_with(expected), "{}", output.out);
}

fn cargo_passes(programs: usize) -> String {
    let program = |n: usize| {
        let tests = (0..20).map(|test| format!("test reads_{n}_{test} ... ok\n"));
        format!(
            "     Running tests/t{n}.rs (target/debug/deps/t{n}-7f3a)\n\nrunning 21 tests\n{}\
             test slow_{n} ... ignored, takes long\n\n\
             test result: ok. 20 passed; 0 failed; 1 ignored; 0 measured; 2 filtered out; \
             finished in 0.01s\n\n",
            tests.collect::<String>()
        )
    };
    (0..programs).map(program).collect()
}

const WARNING: &str = "warning: unused variable: `x`\n --> src/a.rs:3:5\n  |\n3 |     let x = 1;\n  \
                       |         ^ help: prefix it with an underscore\n\n";

#[test]
fn one_line_stands_for_all_tests_if_they_have_passed() {
    let workspace = Workspace::new();
    let below = |log: &str, code: &str| {
        let file = workspace.put("log", log);
        let output = workspace.run(&["run", "--full", "--", "aid", "print", &file, code]);
        assert_eq!(output.exit.to_string(), code);
        output.out.split_once('\n').unwrap().1.to_owned()
    };
    let log = format!("{WARNING}{}Uploaded the report\n", cargo_passes(12));
    assert!(length(&log) > 8000);
    let shown = below(&log, "0");
    let warning = WARNING.trim_end();
    let expected = format!(
        "{warning}\nUploaded the report\n[ash: 240 tests passed in 12 test programs, 12 ignored, 24 \
         filtered out]\n[ash] Full log: ash log 1\n"
    );
    assert_eq!(shown, expected);

    let steps: String = (0..900).map(|n| format!("step {n} is done\n")).collect();
    let shown = below(&(steps + &log), "0");
    assert!(shown.starts_with("[ash: lines 1-"), "{shown}");
    assert!(
        shown.contains("240 tests passed in 12 test programs"),
        "{shown}"
    );
    assert!(shown.contains(warning) && length(&shown) < 1500, "{shown}");

    for (more, code) in [
        ("", "1"),
        ("test bad ... FAILED\n", "0"),
        ("test result: FAILED. 3 passed; 1 failed\n", "0"),
    ] {
        let shown = below(&(log.clone() + more), code);
        assert!(!shown.contains("tests passed in"), "{more}: {shown}");
    }

    let log = cargo_passes(2);
    assert!(length(&log) < 2000);
    let expected = "[ash: 40 tests passed in 2 test programs, 2 ignored, 4 filtered out]\n";
    assert!(below(&log, "0").starts_with(expected));
}

const OPTIONS: &str = "tests/test_options.py";

fn pytest_failures(noise: usize) -> (String, Vec<String>) {
    let of = |n: usize| match n {
        0 => "test_flag[ bar - bar ]".to_owned(),
        n => format!("test_flag[{n}-None]"),
    };
    let names: Vec<String> = (0..33).map(of).collect();
    let mut log: String = (0..noise)
        .map(|n| format!("[{n}/{noise}] make part_{n}.bin\n"))
        .collect();
    log += "============================= test session starts ==============================\n";
    for (n, name) in names.iter().enumerate() {
        log += &format!("{OPTIONS}::test_fine[{n}] PASSED                 [ 10%]\n");
        log += &format!("{OPTIONS}::{name} FAILED                 [ 20%]\n");
    }
    log += "\n=================================== FAILURES ===================================\n";
    for (n, name) in names.iter().enumerate() {
        let got = if n % 5 == 0 { "'bar'" } else { "'False'" };
        log += &format!("___________________________ {name} ___________________________\n\n");
        log += &"            (\"None\", \"fails with an error\", None),\n".repeat(60);
        log += &format!(
            "    def test_flag(value):\n>       assert result.output == repr(expected)\nE       assert \
             \"{got}\" == 'None'\nE         \nE         - None\nE         + {got}\n\n\
             {OPTIONS}:1649: AssertionError\n"
        );
    }
    log += "=========================== short test summary info ============================\n";
    for name in &names {
        log += &format!("FAILED {OPTIONS}::{name} - asse...\n");
    }
    log += "======================== 33 failed, 33 passed in 3.86s =========================\n";
    (log, names)
}

#[test]
fn a_reason_stands_once_below_the_tests_that_have_it() {
    let workspace = Workspace::new();
    let (log, names) = pytest_failures(1500);
    let file = workspace.put("log", &log);
    let out = workspace.aid(&["print", &file, "1"]).out;
    for name in &names {
        assert_eq!(out.matches(&**name).count(), 1, "{name}: {out}");
        assert!(out.contains(&format!(": {OPTIONS}::{name}\n")), "{out}");
    }
    let reason = format!(
        ">       assert result.output == repr(expected)\nE       assert \"'False'\" == 'None'\nE         - \
         None\nE         + 'False'\n{OPTIONS}:1649: AssertionError\n"
    );
    assert_eq!(out.matches(&reason).count(), 1, "{out}");
    assert_eq!(out.matches("+ 'bar'").count(), 1, "{out}");
    assert!(!out.contains("part_1499") && length(&out) < 3500, "{out}");
    assert!(out.contains("all shown. Full log: ash log 1\n"), "{out}");
}

#[test]
fn every_failed_test_has_a_reason_if_the_first_lines_fit() {
    let workspace = Workspace::new();
    let count = 24;
    let place = |n: usize| format!("tests/test_a.py:{}: AssertionError", n + 100);
    let failure = |n: usize| {
        format!(
            "_________ test_{n} _________\n\n    def test_{n}():\n>       assert f({n}) == [\n            1,\n        ]\nE       \
             assert 'got {n}' == 'want {n}'\nE         At index {n} diff: {}\nE         Left contains one more item: {}\n\n{}\n",
            "a".repeat(150),
            "b".repeat(150),
            place(n)
        )
    };
    let failures: String = (0..count).map(failure).collect();
    let listed: String = (0..count)
        .map(|n| format!("FAILED tests/test_a.py::test_{n} - assert 'got {n}'...\n"))
        .collect();
    let log = format!(
        "=========== FAILURES ===========\n{failures}=========== short test summary info ===========\n{listed}{count} failed, 9 passed in 0.12s\n"
    );
    let file = workspace.put("log", &log);
    let out = workspace.aid(&["print", &file, "1"]).out;
    for n in 0..count {
        let start = format!("E       assert 'got {n}' == 'want {n}'\n");
        let test = format!(": tests/test_a.py::test_{n}\n");
        assert_eq!(out.matches(&test).count(), 1, "{out}");
        assert_eq!(out.matches(&start).count(), 1, "{n}: {out}");
        assert!(out.contains(&place(n)), "{n}: {out}");
    }
    let more = out.matches("At index").count();
    assert!((2..count).contains(&more), "{out}");
    assert!(out.contains("in the log; long reasons are cut]\n"), "{out}");
    assert!(
        !out.contains("all shown") && !out.contains("no reason is shown"),
        "{out}"
    );
}

#[test]
fn the_last_line_leads_to_an_error_that_is_not_shown() {
    let workspace = Workspace::new();
    let (log, _) = pytest_failures(0);
    let log = log.replace("- None\n", &format!("- {}\n", "None ".repeat(70)));
    let lines: Vec<&str> = log.lines().collect();
    let file = workspace.put("log", &log);
    for max in ["2600", "4000"] {
        let args = ["run", "--full", "--max-chars", max, "--", "aid", "print"];
        let out = workspace.run(&[&args[..], &[&file, "1"]].concat()).out;
        let (_, last) = out.rsplit_once("Full log: ash log ").unwrap();
        let Some((_, range)) = last.trim().split_once(':') else {
            continue;
        };
        let (start, end) = range.split_once('-').unwrap();
        let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
        assert!(end - start < 50, "{range}");
        let is_error = |line: &&str| line.starts_with("E  ");
        assert!(lines[start - 1..end].iter().any(is_error), "{range}: {out}");
    }
}

#[test]
fn a_success_of_tests_is_its_count_and_its_warnings() {
    let workspace = Workspace::new();
    let shown = |log: &str| {
        let file = workspace.put("log", log);
        let output = workspace.run(&["run", "--full", "--", "aid", "print", &file, "0"]);
        assert_eq!(output.exit, 0);
        assert!(
            output.out.ends_with("[ash] Full log: ash log ") || output.out.contains(" exit=0 ")
        );
        output.out.split_once('\n').unwrap().1.to_owned()
    };
    let head = "============================= test session starts ==============================\n\
                platform linux -- Python 3.13.18, pytest-9.0.3, pluggy-1.7.0 -- /usr/bin/python3\n\
                rootdir: /w\nconfigfile: pyproject.toml\ncollecting ... collected 1336 items\n\n";
    let tests: String = (0..400)
        .map(|n| match n % 20 {
            0 => format!("tests/test_a.py::test_x[{n}] SKIPPED (no wi...)     [ 10%]\n"),
            _ => format!("tests/test_a.py::test_x[{n}] PASSED                 [ 10%]\n"),
        })
        .collect();
    let end = "================= 1314 passed, 21 skipped, 1 xfailed in 1.55s ==================\n";
    let dots = format!("{} [ 50%]\n", "...s....x.".repeat(7)).repeat(15);
    for log in [format!("{head}{tests}\n{end}"), format!("{dots}{end}")] {
        let shown = shown(&log);
        assert!(
            shown.starts_with(&format!("{end}[ash] Full log: ash log ")),
            "{shown}"
        );
    }
    let warnings = "=============================== warnings summary ===============================\n\
                    tests/test_a.py::test_x\n  /w/src/a.py:12: DeprecationWarning: use to_bytes\n    \
                    return want_bytes(x)\n";
    let docs = "\n-- Docs: https://docs.pytest.org/en/stable/how-to/capture-warnings.html\n";
    let with = shown(&format!("{head}{tests}\n{warnings}{docs}{end}"));
    assert!(
        with.starts_with(&format!("{warnings}{end}[ash] ")),
        "{with}"
    );
    let many: String = (0..90)
        .map(|n| {
            format!(
                "  /w/src/a{n}.py:12: Kind{n}Warning: number {n}\n    {}\n",
                "x".repeat(80)
            )
        })
        .collect();
    let section = warnings.split_once('\n').unwrap().0;
    let with = shown(&format!("{head}{tests}\n{section}\n{many}{docs}{end}"));
    for n in 0..90 {
        assert!(
            with.contains(&format!("Kind{n}Warning: number {n}\n")),
            "{with}"
        );
    }
    let printed = "value is 12\n";
    let with = shown(&format!("{head}{tests}{printed}\n{end}done\n"));
    assert!(
        with.starts_with(&format!("{printed}\n{end}done\n")),
        "{with}"
    );
    let progress: String = (0..90)
        .map(|n| format!("[{n}/90] make part_{n}\n"))
        .collect();
    let steps: String = ["one", "two", "three", "four", "five", "six"]
        .map(|step| format!("step {step}\n"))
        .concat();
    let with = shown(&format!("{progress}{steps}{head}{tests}\n{end}done\n"));
    assert!(
        !with.contains("make part_") && !with.contains("step three"),
        "{with}"
    );
    assert!(with.contains("step four\nstep five\nstep six\n"), "{with}");
    assert!(
        with.contains(&format!("{end}done\n[ash] Full log: ")),
        "{with}"
    );
    let build = "   Compiling a v0.1.0\n    Finished in 1s\n".repeat(60);
    assert!(shown(&build).contains("Finished in 1s\n   Compiling"));
}

#[test]
fn nothing_gets_longer() {
    let workspace = Workspace::new();
    let texts = [
        String::new(),
        "x".to_owned(),
        "error: no\n".to_owned(),
        cargo_failures(3),
        cargo_failures(9),
        gradle_failures(4),
        gradle_failures(14),
        "a.py:1:1: E501 line too long\n".repeat(3),
        (0..90)
            .map(|n| format!("src/a{n}.c:{n}:1: warning: unused variable 'x{n}'\n"))
            .collect(),
        with_error_in_the_middle(),
    ];
    for text in &texts {
        let file = workspace.put("log", text);
        for code in ["0", "1"] {
            let output = workspace.run(&["run", "--full", "--", "aid", "print", &file, code]);
            assert_eq!(output.exit.to_string(), code);
            let (_, body) = output.out.split_once('\n').unwrap();
            assert!(length(body) <= length(text) + 1, "{}\n{text}", output.out);
        }
    }
}

#[test]
fn a_failure_without_errors_does_not_look_like_a_success() {
    let workspace = Workspace::new();
    let text: String = (0..3000).map(|n| format!("step {n} is done\n")).collect();
    let file = workspace.put("log", text);
    let output = workspace.aid(&["print", &file, "1"]);
    let hint =
        "[ash] No error line recognised, which does not prove success. Full log: ash log 1\n";
    assert!(output.out.contains(hint), "{}", output.out);
    assert!(
        (7500..=8000).contains(&length(&output.out)),
        "{}",
        length(&output.out)
    );
}

#[test]
fn a_success_shows_its_end_and_counts_errors() {
    let workspace = Workspace::new();
    let file = workspace.put("log", with_error_in_the_middle());
    let output = workspace.aid(&["print", &file, "0"]);
    assert_eq!(output.out.lines().count(), 23, "{}", output.out);
    let hint =
        "[ash] 1 error line recognised although it has succeeded, 0 shown. Full log: ash log 1\n";
    assert!(output.out.ends_with(hint), "{}", output.out);
    let output = workspace.run(&["run", "--raw", "--", "aid", "print", &file]);
    assert_eq!(output.out, with_error_in_the_middle());
    assert_eq!(output.error, "");
}

#[test]
fn ten_directories_share_one_limit() {
    let workspace = Workspace::new();
    let mut args = vec!["run".to_owned()];
    for n in 0..10 {
        let name = format!("project-{n}");
        std::fs::create_dir(workspace.path(&name)).unwrap();
        let text = with_error_in_the_middle();
        assert!(length(&text) > 50_000);
        workspace.put(&format!("{name}/log"), &text);
        args.extend(["-C".to_owned(), name]);
    }
    for n in (0..10).filter(|n| *n != 6) {
        std::fs::write(workspace.path(&format!("project-{n}/good")), "").unwrap();
    }
    args.push("aid print log && aid cat < good".to_owned());
    let output = workspace.run(&args);
    assert_eq!(output.exit, 1);
    assert!(length(&output.out) <= 24_000, "{}", length(&output.out));
    for n in 0..10 {
        let dir = workspace.path(&format!("project-{n}"));
        let end = if n == 6 { "exit=1" } else { "exit=0" };
        let header = format!(" {} {end} ", dir.display());
        assert!(output.out.contains(&header), "{header}");
    }
    let failed = output.out.split("[project-6]").nth(1).unwrap();
    let failed = failed.split("[project-7]").next().unwrap();
    assert!(failed.contains(ERROR), "{failed}");
    let alone = workspace.run(&[
        "run",
        "--full",
        "-C",
        "project-6",
        "aid print log && aid cat < good",
    ]);
    let body = |text: &str| {
        text.split_once('\n')
            .unwrap()
            .1
            .split("Full log")
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(body(failed), body(&alone.out));
    assert!(
        output
            .out
            .contains("\n[ash] 10 targets: 9 ok, 1 failed (project-6)\n")
    );

    for max in [100, 300, 700, 2000, 5000] {
        let max_total = max.to_string();
        let args = [
            &["run", "--full", "--max-total-chars", &max_total].map(str::to_owned),
            &args[1..],
        ]
        .concat();
        let output = workspace.run(&args);
        assert!(length(&output.out) <= max, "{max}: {}", length(&output.out));
        if max >= 700 {
            assert!(
                output.out.contains("[project-6] #"),
                "{max}: {}",
                output.out
            );
        }
        let is_whole = (0..10).all(|n| output.out.contains(&format!("[project-{n}] #")));
        assert!(
            is_whole || output.out.contains(" not listed\n") || max <= 300,
            "{}",
            output.out
        );

        let mut json_args = args.clone();
        json_args.insert(1, "--json".to_owned());
        let json = workspace.run(&json_args).json();
        let results = json["data"]["results"].as_array().unwrap();
        assert_eq!(results.len(), 10);
        let outputs = results
            .iter()
            .map(|result| length(result["output"].as_str().unwrap()));
        assert!(outputs.sum::<usize>() <= max);
    }
}

#[test]
fn raw_output_of_several_directories_keeps_its_groups() {
    let workspace = Workspace::new();
    workspace.put("x", "\u{1b}[31mred\u{1b}[0m\rno end");
    let output = workspace.run(&[
        "run", "--raw", "-C", "a", "-C", "b", "--", "aid", "print", "../x",
    ]);
    let groups: Vec<&str> = output.out.split("\n\n").collect();
    assert_eq!(groups.len(), 3, "{}", output.out);
    for (group, name) in groups.iter().zip(["a", "b"]) {
        assert!(group.starts_with(&format!("[{name}] #")), "{group}");
        assert!(
            group.ends_with("\n\u{1b}[31mred\u{1b}[0m\rno end"),
            "{group}"
        );
    }
    assert_eq!(groups[2], "[ash] 2 targets: 2 ok\n");
    let output = workspace.run(&["run", "--raw", "--json", "--", "aid", "out", "x"]);
    assert_eq!(output.exit, 125);
}

#[test]
fn json_of_a_run() {
    let workspace = Workspace::new();
    let output = workspace.run(&["run", "--json", "-C", "a", "--", "aid", "fail", "3", "x"]);
    let mut json = output.json();
    let result = &mut json["data"]["results"][0];
    assert!(result["duration_ms"].take().as_u64().is_some());
    let log = workspace.session().join("logs").join("1.log");
    assert_eq!(
        json,
        json!({
            "schema": 1,
            "ok": false,
            "command": "run",
            "data": {
                "exit_code": 3,
                "results": [{
                    "run": 1,
                    "job": null,
                    "slot": null,
                    "dir": workspace.path("a").to_str().unwrap(),
                    "status": "exited",
                    "exit_code": 3,
                    "signal": null,
                    "duration_ms": null,
                    "output": "x\n",
                    "truncated": false,
                    "omitted_lines": 0,
                    "error_lines": 0,
                    "error_lines_shown": 0,
                    "log": log.to_str().unwrap(),
                }],
            },
            "truncated": false,
            "next": null,
            "error": null,
        })
    );
}

#[test]
fn every_answer_has_the_same_outer_fields() {
    let workspace = Workspace::new();
    let long = workspace.put("long", with_error_in_the_middle());
    for (args, exit, command) in [
        (
            &["run", "--json", "--", "aid", "out", "x"][..],
            0,
            json!("run"),
        ),
        (
            &["run", "--json", "--", "aid", "fail", "3"],
            3,
            json!("run"),
        ),
        (
            &[
                "run",
                "--json",
                "--timeout",
                "100ms",
                "--",
                "aid",
                "sleep",
                "9000",
            ],
            124,
            json!("run"),
        ),
        (
            &["run", "--json", "--", "aid", "print", &long, "1"],
            1,
            json!("run"),
        ),
        (
            &["run", "--json", "-C", "missing", "--", "aid"],
            125,
            json!("run"),
        ),
        (&["run", "--json", "aid out $x"], 125, json!("run")),
        (&["run", "--json"], 125, json!("run")),
        (&["run", "--json", "--nope"], 125, json!("run")),
        (
            &["--json", "run", "-j", "0", "--", "aid"],
            125,
            json!("run"),
        ),
        (&["log", "--json"], 0, json!("log")),
        (&["log", "--json", "2"], 0, json!("log")),
        (&["log", "--json", "99"], 125, json!("log")),
        (&["log", "--json", "x"], 125, json!("log")),
        (&["skills", "--json"], 0, json!("skills")),
        (&["skills", "--json", "run"], 0, json!("skills")),
        (&["skills", "--json", "rnu"], 125, json!("skills")),
        (&["--json", "nope"], 125, json!(null)),
        (&["--json", "cd", "a"], 125, json!(null)),
    ] {
        let output = workspace.run(args);
        assert_eq!(output.exit, exit, "{args:?}: {output:?}");
        let json = output.json();
        let fields: Vec<&String> = json.as_object().unwrap().keys().collect();
        let mut expected = [
            "schema",
            "ok",
            "command",
            "data",
            "truncated",
            "next",
            "error",
        ];
        expected.sort_unstable();
        let mut fields: Vec<&str> = fields.into_iter().map(String::as_str).collect();
        fields.sort_unstable();
        assert_eq!(fields, expected, "{args:?}");
        assert_eq!(
            (&json["schema"], &json["command"]),
            (&json!(1), &command),
            "{args:?}"
        );
        assert_eq!(json["ok"], exit == 0, "{args:?}");
        assert_eq!(json["error"].is_null(), exit != 125, "{args:?}");
        assert_eq!(json["data"].is_null(), exit == 125, "{args:?}");
        assert_eq!(json["truncated"], !json["next"].is_null(), "{args:?}");
    }
    let json = workspace.run(&["run", "--json", "aid out $x"]).json();
    assert_eq!(json["error"]["code"], "unsupported_syntax");
    let json = workspace
        .run(&["run", "--json", "-C", "x", "--", "aid"])
        .json();
    assert_eq!(json["error"]["code"], "directory");
}

#[test]
fn the_next_command_continues() {
    let workspace = Workspace::new();
    let text = with_error_in_the_middle();
    let file = workspace.put("log", &text);
    let mut json = workspace
        .run(&["run", "--json", "--", "aid", "print", &file, "0"])
        .json();
    let mut read = String::new();
    let last = json["data"]["results"][0]["output"].as_str().unwrap();
    let last = last
        .split_once("left out, 1 error line]\n")
        .unwrap()
        .1
        .to_owned();
    while let Some(next) = json["next"].as_array() {
        let next: Vec<&str> = next.iter().map(|arg| arg.as_str().unwrap()).collect();
        assert_eq!(next[0], "ash");
        json = workspace
            .run(&[&next[1..], &["--json", "--max-chars", "40000"]].concat())
            .json();
        read += json["data"]["output"].as_str().unwrap();
    }
    assert_eq!(read + &last, text);
}

#[test]
fn a_log_that_is_full_ends_the_command() {
    use ash::capture::Mode;
    use ash::protocol::{LogLimit, Reply, Request, Start, Status, receive, send};

    let workspace = Workspace::new();
    let mut job = common::job(&workspace, 1, "aid flood; aid touch after", Mode::Merged);
    job.log_limit = LogLimit::End(100_000);
    let mut supervisor = Command::new(env!("CARGO_BIN_EXE_ash"))
        .arg(ash::supervisor::COMMAND)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = supervisor.stdin.take().unwrap();
    let mut from = supervisor.stdout.take().unwrap();
    let start = Start {
        jobs: vec![job],
        folder: None,
        is_locked: true,
        concurrency: 1,
        fail_fast: false,
        is_alone: false,
        name: None,
    };
    send(&mut to, &Request::Start(start)).unwrap();
    let mut outcomes = None;
    while let Some(reply) = receive::<Reply>(&mut from).unwrap() {
        if let Reply::Done { outcomes: done } = reply {
            outcomes = Some(done);
        }
    }
    let outcome = &outcomes.unwrap()[0];
    assert_eq!(
        (outcome.status, outcome.exit_code),
        (Status::OutputLimit, Some(125))
    );
    assert_eq!(
        std::fs::metadata(workspace.path("1.log")).unwrap().len(),
        100_000
    );
    assert!(!workspace.path("a/after").exists());
    supervisor.wait().unwrap();
}
