mod common;

use std::env::consts::EXE_SUFFIX;
use std::fs;

use ash::cmdline::Script;
use ash::verdict::{Mismatch, Watched};
use common::{Output, Workspace, aid};
use serde_json::{Value, json};

fn judge(line: &str, log: &str) -> Option<Mismatch> {
    let script = Script::from_shell(&line.into());
    Watched::of(&script).judge(log, false)
}

fn said(line: &str, log: &str) -> Option<String> {
    judge(line, log).map(|found| found.text)
}

fn logs(folder: &str) -> Vec<(String, String, String)> {
    let folder = format!("{}/tests/logs/{folder}", env!("CARGO_MANIFEST_DIR"));
    let files = fs::read_dir(folder).unwrap();
    let files = files.map(|file| {
        let path = file.unwrap().path();
        let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let (first, log) = text.split_once('\n').unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let line = first.strip_prefix("$ ").unwrap().to_owned();
        (name, line, log.to_owned())
    });
    files.collect()
}

const FORMS: [&str; 7] = [
    "CMD | cat",
    "CMD 2>&1 | tail -n 300; echo done",
    "for i in 1; do CMD; done | cat",
    "CMD > out.txt 2>&1; cat out.txt",
    "make test",
    "npm test 2>&1 | tail",
    "./test.sh; echo done",
];

#[test]
fn no_real_log_of_a_success_is_taken_for_a_failure() {
    let logs = logs("passed");
    assert!(logs.len() >= 20, "{}", logs.len());
    for (name, line, log) in logs {
        for form in FORMS.iter().chain(&["CMD"]) {
            let line = form.replace("CMD", &line);
            assert_eq!(judge(&line, &log), None, "{name}: {line}");
        }
    }
}

#[test]
fn a_failure_behind_a_pipe_is_found_in_real_logs() {
    for (name, line, log) in logs("failed") {
        for form in FORMS {
            if form == "for i in 1; do CMD; done | cat" && line.contains(" | ") {
                continue;
            }
            let is_named = form.contains("CMD");
            if !is_named && ["make-tail", "tsc", "tsc-pretty"].contains(&&*name) {
                continue;
            }
            let line = form.replace("CMD", &line);
            let found = judge(&line, &log);
            assert!(
                found.is_some_and(|found| found.has_failed),
                "{name}: {line}"
            );
        }
    }
}

#[test]
fn the_logs_of_other_tests_are_read_as_well() {
    for (tool, line) in [
        ("bun", "bun test"),
        ("cargo", "cargo test"),
        ("go", "go test ./..."),
        ("gradle", "./gradlew test"),
        ("jest", "npx jest"),
        ("maven", "mvn test"),
        ("mocha", "npx mocha"),
        ("node", "node --test"),
        ("pytest", "pytest"),
        ("pytestq", "pytest -q"),
        ("unittest", "python3 -m unittest"),
        ("vitest", "npx vitest run"),
    ] {
        for count in [1, 2] {
            let path = format!(
                "{}/tests/logs/{tool}-{count}.txt",
                env!("CARGO_MANIFEST_DIR")
            );
            let log = fs::read_to_string(path).unwrap();
            let found = judge(&format!("{line} | cat"), &log);
            assert!(
                found.is_some_and(|found| found.has_failed),
                "{tool}-{count}"
            );
        }
    }
}

#[test]
fn the_number_of_failed_tests_is_that_of_the_runner() {
    for (name, expected) in [
        ("pytest", "1 test failed"),
        ("pytest-error", "tests failed"),
        ("unittest", "1 test failed"),
        ("make-ignored", "1 test failed"),
        ("make-tail", "make failed"),
        ("cargo", "1 test failed"),
        ("cargo-all", "2 tests failed"),
        ("cargo-tail", "1 test failed"),
        ("cargo-build", "the build failed"),
        ("nextest", "2 tests failed"),
        ("go", "tests failed"),
        ("go-tail", "tests failed"),
        ("jest", "1 test failed"),
        ("vitest", "1 test failed"),
        ("mocha", "1 test failed"),
        ("node", "1 test failed"),
        ("bun", "1 test failed"),
        ("deno", "1 test failed"),
        ("playwright", "1 test failed"),
        ("minitest", "1 test failed"),
        ("testunit", "1 test failed"),
        ("ctest", "1 test failed"),
        ("gradle", "1 test failed"),
        ("tsc", "the build failed"),
        ("tsc-pretty", "the build failed"),
    ] {
        let mut all = logs("failed").into_iter();
        let (_, line, log) = all.find(|(other, ..)| other == name).unwrap();
        let found = said(&format!("{line}; echo done"), &log);
        assert_eq!(found.as_deref(), Some(expected), "{name}");
    }
}

#[test]
fn that_no_test_ran_is_found_in_real_logs() {
    for (name, line, log) in logs("empty") {
        let found = judge(&line, &log);
        let expected = Mismatch {
            has_failed: false,
            text: "0 tests ran".to_owned(),
        };
        assert_eq!(found, Some(expected), "{name}: {line}");
    }
}

const BAD: &str = "FAILED a.py::test_b - assert 1 == 2\n1 failed, 2 passed in 0.10s\n";
const GOOD: &str = "3 passed in 0.10s\n";
const WHY: &str =
    "[ash] the exit code is 1 because of that; ash run --allow-failures leaves it at 0\n";

fn with_runners() -> Workspace {
    let workspace = Workspace::posix();
    for folder in ["", "a/", "b/"] {
        for name in ["pytest", "cargo", "go"] {
            let copy = workspace.path(&format!("{folder}{name}{EXE_SUFFIX}"));
            fs::copy(aid(), copy).unwrap();
        }
        workspace.put(&format!("{folder}bad"), BAD);
        workspace.put(&format!("{folder}good"), GOOD);
        workspace.put(
            &format!("{folder}test.sh"),
            "./pytest print bad 1\necho done\nexit 0\n",
        );
    }
    workspace
}

fn first(output: &Output) -> &str {
    let first = output.out.lines().next().unwrap_or_default();
    first.rsplit_once(" (").map_or(first, |(before, _)| before)
}

fn has_failed(output: &Output) -> bool {
    let is_told = first(output).ends_with(" exit=0, but 1 test failed");
    assert_eq!(is_told, output.exit == 1, "{}", output.out);
    is_told
}

const HIDING: [&[&str]; 4] = [
    &["run", "--shell", "./pytest print bad 1 | tail -n 1"],
    &["run", "--shell", "./pytest print bad 1; echo done"],
    &["run", "./pytest print bad 1; aid out done"],
    &["run", "--shell", "sh test.sh"],
];

#[test]
fn a_failed_test_whose_exit_code_is_lost_makes_ash_fail() {
    let workspace = with_runners();
    for args in HIDING {
        let output = workspace.run(args);
        assert!(has_failed(&output), "{args:?}: {}", output.out);
        assert!(output.out.contains(WHY), "{}", output.out);
        assert!(has_failed(&workspace.run(&["again"])), "{args:?}");
    }
    for line in [
        "./pytest print good | tail -n 1",
        "cat bad",
        "./pytest print bad 1 || ./pytest print good",
    ] {
        let output = workspace.run(&["run", "--shell", line]);
        assert_eq!(
            (output.exit, first(&output).ends_with(" exit=0")),
            (0, true),
            "{line}"
        );
    }
    let output = workspace.run(&["run", "--shell", "./pytest print bad 1"]);
    assert_eq!(
        (output.exit, output.out.contains("but")),
        (1, false),
        "{}",
        output.out
    );
}

#[test]
fn who_ignores_a_failure_on_purpose_says_so_once() {
    let workspace = with_runners();
    for args in HIDING {
        let args = [&args[..1], &["--allow-failures"], &args[1..]].concat();
        for args in [&args[..], &["again"]] {
            let output = workspace.run(args);
            let is_plain = first(&output).ends_with(" exit=0");
            assert_eq!((output.exit, is_plain), (0, true), "{}", output.out);
        }
    }
    workspace.run(HIDING[0]);
    assert_eq!(workspace.run(&["again", "--allow-failures"]).exit, 0);
    assert_eq!(workspace.run(&["again"]).exit, 0);
}

#[test]
fn every_way_to_get_a_result_tells_of_the_hidden_failure() {
    let workspace = with_runners();
    let line = "./pytest print bad 1; sleep 1";
    let output = workspace.run(&["run", "--detach-after", "200ms", "--shell", line]);
    assert_eq!(output.exit, 75, "{}", output.out);
    assert!(has_failed(&workspace.run(&["wait", "1"])));
    let output = workspace.run(&["log", "1"]);
    assert_eq!(
        (output.exit, output.out.contains("but 1 test failed")),
        (0, true)
    );

    let line = HIDING[0][2];
    let output = workspace.run(&["run", "--raw", "--shell", line]);
    assert_eq!(
        (output.exit, &*output.out),
        (1, "1 failed, 2 passed in 0.10s\n")
    );
    assert!(
        output.error.contains(" exit=0, but 1 test failed ("),
        "{}",
        output.error
    );
    assert!(output.error.ends_with(WHY), "{}", output.error);

    let output = workspace.run(&["run", "--json", "--shell", line]);
    assert_eq!(output.exit, 1);
    let answer = output.json();
    assert_eq!(answer["ok"], false);
    assert_eq!(answer["data"]["exit_code"], 1);
    let result = &answer["data"]["results"][0];
    assert_eq!(
        (&result["exit_code"], &result["mismatch"]),
        (&json!(1), &json!("1 test failed"))
    );

    let output = workspace.run(&["start", "job", "--shell", line]);
    let output = match output.exit {
        0 => workspace.run(&["wait", "job"]),
        _ => output,
    };
    assert!(has_failed(&output), "{}", output.out);

    workspace.put("b/bad", GOOD);
    let output = workspace.run(&["run", "-C", "b", "-C", "a", "--shell", line]);
    assert_eq!(output.exit, 1, "{}", output.out);
    assert!(
        output.out.contains("2 targets: 1 ok, 1 failed (a)"),
        "{}",
        output.out
    );
    let output = workspace.run(&["status"]);
    assert!(
        output.out.contains("a exit=0, but 1 test failed"),
        "{}",
        output.out
    );
}

#[test]
fn a_record_keeps_the_exit_code_of_the_command() {
    let workspace = with_runners();
    workspace.run(HIDING[0]);
    let record = fs::read(workspace.session().join("runs/1.json")).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(record["exit_code"], 0);
    let expected = json!({"has_failed": true, "text": "1 test failed"});
    assert_eq!(record["mismatch"], expected);
}

#[test]
fn that_no_test_ran_is_said_and_changes_nothing() {
    let workspace = with_runners();
    let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n";
    workspace.put("none", none);
    workspace.put(
        "some",
        format!("{none}{}", none.replace("0 passed", "2 passed")),
    );
    workspace.put("go-none", "ok  \tx\t0.002s [no tests to run]\n");
    workspace.put(
        "go-some",
        "ok  \tx\t0.002s [no tests to run]\nok  \ty\t0.1s\n",
    );
    for (line, is_told) in [
        ("./cargo test none", true),
        ("./go test go-none", true),
        ("./cargo test some", false),
        ("./go test go-some", false),
        ("aid print none", false),
    ] {
        let output = workspace.run(&["run", line]);
        let found = first(&output).ends_with(" exit=0, but 0 tests ran");
        assert_eq!((output.exit, found), (0, is_told), "{line}: {}", output.out);
    }
}

fn script(workspace: &Workspace, code: &str) -> Output {
    workspace.run(&["eval", code])
}

#[test]
fn a_script_that_does_not_look_at_a_failed_test_fails() {
    let workspace = with_runners();
    let bad = "ash.run('./pytest print bad 1')";
    let hidden = "ash.run({ shell: './pytest print bad 1 | tail -n 1' })";
    for (code, command) in [
        (format!("await {bad}"), "./pytest print bad 1 (exit=1)"),
        (
            format!("return (await {bad}).stdout.length"),
            "./pytest print bad 1 (exit=1)",
        ),
        (
            format!("const [{{ stdout }}] = await Promise.all([{bad}]); console.log(stdout)"),
            "./pytest print bad 1 (exit=1)",
        ),
        (
            format!("await {hidden}"),
            "| tail -n 1 (exit=0, but 1 test failed)",
        ),
    ] {
        let output = script(&workspace, &code);
        assert_eq!(output.exit, 1, "{code}");
        let start = "[ash] failed, but the script has not looked: #";
        assert!(output.error.starts_with(start), "{code}: {}", output.error);
        assert!(output.error.contains(command), "{code}: {}", output.error);
    }
    let output = workspace.run(&["eval", "--json", &format!("await {bad}")]);
    let answer = output.json();
    assert_eq!((output.exit, &answer["ok"]), (1, &json!(false)));
    assert_eq!(answer["data"]["exit_code"], 1);
    let unchecked = &answer["data"]["unchecked"][0];
    assert_eq!(unchecked["command"], "./pytest print bad 1");
    assert_eq!(unchecked["result"], "exit=1");
}

#[test]
fn a_script_that_looks_at_its_results_is_left_alone() {
    let workspace = with_runners();
    let bad = "ash.run('./pytest print bad 1')";
    for code in [
        format!("return (await {bad}).ok"),
        format!("return (await {bad}).code"),
        format!("return (await {bad}).failedTests.length"),
        format!("return (await {bad}).errors.length"),
        format!("return await {bad}"),
        format!("return {{ all: [await {bad}] }}"),
        format!("console.log(await {bad})"),
        format!("console.log(`${{await {bad}}}`)"),
        format!("const {{ code, stdout }} = await {bad}; return stdout"),
        format!("const see = r => r.ok; const r = await {bad}; return see(r)"),
        format!("const r = {{ ...await {bad} }}; return 1"),
        format!("try {{ if (!(await {bad}).ok) throw new Error('x') }} catch {{ return 1 }}"),
        "await ash.run('./pytest print good'); return 1".to_owned(),
        "return (await ash.run('aid fail 3')).stdout".to_owned(),
    ] {
        let output = script(&workspace, &code);
        let is_silent = !output.error.contains("looked");
        assert_eq!(
            (output.exit, is_silent),
            (0, true),
            "{code}: {}",
            output.error
        );
    }
    let code = "const r = await ash.run({ shell: './pytest print bad 1 | tail -n 1' }); \
                return [r.ok, r.code, r.mismatch]";
    assert_eq!(
        script(&workspace, code).out,
        "[false,1,\"1 test failed\"]\n"
    );
    let output = script(
        &workspace,
        "return (await ash.run('./pytest print good')).mismatch",
    );
    assert_eq!((&*output.out, &*output.error), ("null\n", ""));
}

#[test]
fn other_commands_that_failed_are_only_listed() {
    let workspace = with_runners();
    let output = script(&workspace, "await ash.run('aid fail 3'); return 1");
    let expected = "[ash] failed, but the script has not looked: #1 aid fail 3 (exit=3)\n";
    assert_eq!((output.exit, &*output.error), (0, expected));
    let output = script(
        &workspace,
        "return JSON.parse((await ash.run('aid fail 3')).stdout)",
    );
    assert_eq!(output.exit, 1);
    assert!(
        output.error.contains("looked: #2 aid fail 3 (exit=3)\n"),
        "{}",
        output.error
    );
    if cfg!(unix) {
        let output = script(&workspace, "await ash.run('grep nothing good'); return 1");
        assert_eq!((output.exit, &*output.error), (0, ""));
    }

    let code = "const all = await Promise.all([1, 2].map(n => ash.run(`./pytest print bad ${n}`))); \
                return all.every(r => r.ok)";
    let output = script(&workspace, code);
    assert_eq!((output.exit, &*output.out), (0, "false\n"));
    assert!(output.error.contains("looked: #"), "{}", output.error);
    assert!(
        !output.error.contains("the exit code is 1"),
        "{}",
        output.error
    );
}

#[test]
fn a_time_limit_and_what_is_not_made_again_count_as_well() {
    let workspace = with_runners();
    let code = "await ash.run('./pytest sleep 20000', { timeoutMs: 50 }); return 1";
    let output = script(&workspace, code);
    assert_eq!(output.exit, 1);
    assert!(
        output.error.contains("./pytest sleep 20000 (timeout)"),
        "{}",
        output.error
    );

    let code = "const r = await ash.run('./pytest print bad 1'); return 1";
    assert_eq!(script(&workspace, code).exit, 1);
    let output = workspace.run(&["eval", "--fix", "return 1", "return 2"]);
    assert_eq!((output.exit, &*output.out), (1, "2\n"));
    assert!(
        output.error.contains("looked: #2 ./pytest"),
        "{}",
        output.error
    );
    assert!(
        output.error.contains("1 call not made again"),
        "{}",
        output.error
    );
    let output = workspace.run(&["eval", "--fix", "return 2", "return r.ok"]);
    assert_eq!((output.exit, &*output.out), (0, "false\n"));

    let code = "const r = await ash.run('./pytest sleep 3000', { detachAfterMs: 50 }); return 1";
    let output = script(&workspace, code);
    assert_eq!(output.exit, 0, "{}", output.error);
    assert!(output.error.contains("still running"), "{}", output.error);
}

#[test]
fn again_names_another_test_that_still_fails() {
    let workspace = with_runners();
    workspace.put("other", GOOD);
    let note = |output: &Output| {
        let lines = output.out.lines();
        let mut found =
            lines.filter_map(|line| line.strip_prefix("[ash] also failed, not run again: "));
        found.next().map(str::to_owned)
    };
    let command = "./pytest print bad 1";
    workspace.line(command);
    assert_eq!(note(&workspace.run(&["again"])), None);
    workspace.line("./pytest print good");
    let output = workspace.run(&["again"]);
    assert_eq!(
        note(&output),
        Some(format!("#2 {command} (ash again 2)")),
        "{}",
        output.out
    );
    assert_eq!(output.exit, 0);
    let output = workspace.run(&["again", "--json"]);
    let result = &output.json()["data"]["results"][0];
    assert_eq!(
        result["also_failed"],
        json!([{"run": 2, "command": command}])
    );
    assert_eq!(note(&workspace.run(&["again", "3"])), None);

    workspace.run(&["run", "--shell", "./pytest print other | tail -n 1"]);
    workspace.put("other", BAD);
    workspace.run(&["run", "--shell", "./pytest print other | tail -n 1"]);
    workspace.line("./pytest print good");
    let found = note(&workspace.run(&["again"])).unwrap();
    let expected =
        format!("#8 ./pytest print other | tail -n 1 (ash again 8), #2 {command} (ash again 2)");
    assert_eq!(found, expected);

    workspace.line("./pytest print good && ./pytest print other || aid fail 1");
    workspace.put("other", GOOD);
    workspace.run(&["run", "--shell", "./pytest print other | tail -n 1"]);
    let found = note(&workspace.run(&["again"])).unwrap();
    assert!(!found.contains("#8") && found.contains("#2"), "{found}");

    workspace.line(command);
    workspace.line("aid out a.py::test_b && ./pytest print good");
    workspace.run(&["run", "--", "./pytest", "print", "good"]);
    assert!(note(&workspace.run(&["again"])).is_some());
    workspace.put("run-tests.sh", "echo fine\n");
    workspace.run(&["run", "--", "sh", "run-tests.sh"]);
    assert_eq!(note(&workspace.run(&["again"])), None);
}
