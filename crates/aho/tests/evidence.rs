mod common;

use std::fs;
use std::process::Command;

use common::work::{CHECK, Work};
use common::{finish, printed, text};
use serde_json::Value;

const PASSES: &str = "aid cat < ../good";
const GOOD: &str = "test reads_b ... ok\n\ntest result: ok. 1 passed; 0 failed; finished in 0.1s\n";

impl Work {
    fn aed(&self, args: &[&str], input: &str) -> String {
        let mut command = Command::new("aed");
        command.args(args);
        self.prepare(&mut command, "a");
        let output = finish(command, input);
        text(&output.stdout).to_owned() + text(&output.stderr)
    }

    fn failed(&self, args: &[&str], input: &str) -> String {
        let output = self.aed(args, input);
        let (_, rest) = output
            .split_once("aed retry ")
            .unwrap_or_else(|| panic!("{output}"));
        rest[..5].to_owned()
    }

    fn refused(&self, args: &[&str], code: i32) -> String {
        let output = self.call(args);
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        text(&output.stderr).to_owned()
    }
}

fn python(test: &str) -> Work {
    let work = Work::new(test);
    work.put("good", GOOD);
    work.put("a/a.py", "x = 1\ny = 2\n");
    work.git(&["add", "--all"]);
    work.git(&["commit", "--quiet", "--message=y"]);
    work
}

#[test]
fn a_note_about_an_edit_that_was_not_written_says_so_until_it_is() {
    let work = python("unwritten");
    let id = work.failed(&["apply", "a.py"], "@@ replace\nx = 7\n@@ with\nx = 30\n");
    let doubt = format!("an edit of a.py was not written (aed retry {id})");
    let note = ["add", "note", "a.py", "x", "x is 30 now"];
    assert_eq!(
        work.run(&note),
        format!("noted n1 | a.py:1 variable x | {doubt}\n")
    );
    work.run(&["add", "note", "one.txt:1", "about another file"]);
    let listed = work.run(&["notes"]);
    let line = format!("\nn1 a.py:1 variable x | same | {doubt} | x is 30 now\n");
    assert!(listed.contains(&line), "{listed}");
    let all = work.run(&[]);
    let line = format!("\nin doubt\n  n1 a.py:1 x | {doubt} | x is 30 now\n");
    assert!(all.contains(&line), "{all}");
    assert_eq!(all.matches("x is 30 now").count(), 1, "{all}");
    let json = work.json(&["notes"]);
    assert_eq!(json["data"]["notes"][0]["doubt"], doubt);
    assert_eq!(json["data"]["notes"][1]["doubt"], Value::Null);
    assert!(
        work.run(&["show", "n1"])
            .contains(&format!(" | {doubt} | "))
    );

    work.aed(&["retry", &id, "a.py"], "@@ replace\nx = 1\n");
    for args in [&[][..], &["notes"], &["show", "n1"]] {
        let all = work.run(args);
        assert!(!all.contains("was not written"), "{all}");
        assert!(!all.contains("in doubt"), "{all}");
    }
}

#[test]
fn the_same_edit_by_another_call_takes_the_doubt_away() {
    let work = python("another-call");
    work.failed(&["replace", "x = 7", "x = 30", "a.py"], "");
    let noted = work.run(&["add", "note", "a.py", "x", "x is 30 now"]);
    assert!(noted.contains(" | an edit of a.py was not written (aed retry "));
    work.aed(&["replace", "y = 2", "y = 3", "a.py"], "");
    assert!(work.run(&["notes"]).contains("was not written"));
    work.aed(&["replace", "x = 1", "x = 30", "a.py"], "");
    let listed = work.run(&["notes"]);
    assert!(!listed.contains("was not written"), "{listed}");

    let again = work.aed(&["replace", "x = 1", "x = 30", "a.py"], "");
    assert!(again.contains("aed retry "), "{again}");
    let noted = work.run(&["add", "note", "a.py", "x", "it is there already"]);
    assert_eq!(noted, "noted n2 | a.py:1 variable x\n");
}

#[test]
fn a_failure_of_another_session_or_of_long_ago_marks_nothing() {
    let work = python("strangers");
    let id = work.failed(&["replace", "x = 7", "x = 30", "a.py"], "");
    let note = ["add", "note", "a.py", "x", "x is 30 now"];
    let mut command = work.command(&note);
    command.env("ASH_SESSION", "two");
    let noted = printed(&command.output().unwrap(), &note);
    assert_eq!(noted, "noted n1 | a.py:1 variable x\n");

    let folders = fs::read_dir(work.path("tmp")).unwrap().flatten();
    let mut kept = folders.map(|folder| folder.path().join(format!("{id}.batch")));
    let kept = kept.find(|path| path.is_file()).unwrap();
    let at = |minutes: u64| {
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60);
        for path in [work.path("a/a.py"), kept.clone()] {
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        }
    };
    at(31);
    assert_eq!(work.run(&note), "noted n2 | a.py:1 variable x\n");
    at(29);
    assert!(work.run(&note).contains("was not written"));
    at(120);
    assert_eq!(work.run(&["notes"]).matches("was not written").count(), 1);
}

#[test]
fn a_decision_rests_on_a_run_that_has_passed() {
    let work = python("run");
    let decision = |run: &'static str| ["add", "decision", "tests pass", "--run", run];
    assert!(work.refused(&decision("1"), 1).contains("has no runs yet"));
    work.ash(&["run", CHECK]);
    assert_eq!(
        work.refused(&decision("1"), 1),
        "error: nothing was noted: run 1 ended with exit=101; to see it: ash log 1\n"
    );
    assert!(
        work.refused(&decision("9"), 1)
            .contains("has no run 9; the latest is 1")
    );
    let end = "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; finished in 0.1s";
    work.put("a/test.sh", &format!("echo '{end}'\necho done\n"));
    work.ash(&["run", "sh test.sh"]);
    if cfg!(unix) {
        assert_eq!(
            work.refused(&["add", "note", "a.py", "x", "fine", "--run", "2"], 1),
            "error: nothing was noted: run 2 ended with exit=0, but 1 test failed; to see it: \
             ash log 2\n"
        );
    }
    work.ash(&["start", "srv", "--", "aid", "sleep", "60000"]);
    let open = work.refused(&decision("3"), 1);
    assert!(
        open.contains("run 3 has not ended yet; to wait for it: ash wait 3"),
        "{open}"
    );
    work.ash(&["stop", "srv"]);
    for kind in ["rule", "next"] {
        let error = work.refused(&["add", kind, "x", "--run", "1"], 2);
        assert!(
            error.contains(&format!("a '{kind}' rests on no run")),
            "{error}"
        );
    }
    assert!(
        work.refused(&["add", "decision", "x", "--run", "b"], 2)
            .contains("no number of a run")
    );
    assert!(!work.state().exists(), "nothing was noted");
    assert_eq!(
        work.run(&["add", "failed", "the old way", "--run", "#1"]),
        "noted 1 | failed\n"
    );
    work.ash(&["run", PASSES]);
    assert_eq!(work.run(&decision("4")), "noted 2 | decision\n");
    assert_eq!(
        work.run(&["show", "2"]),
        "decision | run 4\n  2 tests pass\n"
    );
    let json = work.json(&[]);
    let entry = &json["data"]["entries"][1];
    assert_eq!(entry["evidence"]["run"]["number"], 4);
    assert_eq!(entry["evidence"]["run"]["code"], Value::Null);
    assert_eq!(entry["doubt"], Value::Null);
}

#[test]
fn several_lines_can_name_their_runs() {
    let work = python("run-lines");
    work.ash(&["run", PASSES]);
    work.ash(&["run", CHECK]);
    let lines = "{\"kind\":\"decision\",\"text\":\"a\",\"run\":1}\n\
                 {\"path\":\"a.py\",\"symbol\":\"x\",\"text\":\"b\",\"run\":RUN}\n";
    let output = work.given(&["add", "-"], &lines.replace("RUN", "2"));
    assert_eq!(output.status.code(), Some(1));
    let error = text(&output.stderr);
    assert!(
        error.contains("line 2, so nothing was noted: run 2 ended with exit=101"),
        "{error}"
    );
    let output = work.given(&["add", "-"], &lines.replace("RUN", "1"));
    assert_eq!(
        printed(&output, &[]),
        "noted 1 | decision\nnoted n1 | a.py:1 variable x\n"
    );
}

#[test]
fn code_that_has_changed_since_the_run_is_named() {
    let work = python("code");
    work.put("a/two.txt", "2\n");
    work.put("a/test_new.py", "1\n");
    work.put("a/README.md", "1\n");
    work.ash(&["run", PASSES]);
    work.run(&["add", "decision", "tests pass", "--run", "1"]);
    work.run(&["add", "note", "one.txt:1", "fine", "--run", "1"]);
    let doubt = || {
        let all = work.run(&[]);
        let listed = work.run(&["notes"]);
        let found = all.contains("in doubt");
        assert_eq!(
            found,
            listed.contains("code changed since run 1"),
            "{listed}"
        );
        let (_, rest) = all.split_once("in doubt\n  1 decision | ")?;
        let (doubt, rest) = rest.split_once(" | tests pass\n").unwrap();
        assert!(
            rest.starts_with(&format!("  n1 one.txt:1 | {doubt} | fine\n")),
            "{all}"
        );
        Some(doubt.to_owned())
    };
    assert_eq!(doubt(), None);

    let text = fs::read(work.path("a/a.py")).unwrap();
    fs::write(work.path("a/a.py"), &text).unwrap();
    assert_eq!(doubt(), None, "written again as it was");
    work.git(&["add", "--all"]);
    work.git(&["commit", "--quiet", "--message=z"]);
    assert_eq!(doubt(), None, "a commit changes no code");
    work.put("a/README.md", "2\n");
    work.put("a/.coverage", "2\n");
    assert_eq!(doubt(), None, "no code");

    let changed = |files: &str| Some(format!("code changed since run 1: {files}"));
    work.put("a/a.py", "x = 2\n");
    assert_eq!(doubt(), changed("a.py"));
    work.git(&["commit", "--quiet", "--all", "--message=z"]);
    assert_eq!(doubt(), changed("a.py"), "after a commit, too");
    fs::write(work.path("a/a.py"), &text).unwrap();
    assert_eq!(doubt(), None, "taken back");
    fs::remove_file(work.path("a/test_new.py")).unwrap();
    work.put("a/two.txt", "3\n");
    assert_eq!(doubt(), changed("two.txt, test_new.py"));

    work.ash(&["run", PASSES]);
    let noted = work.run(&["add", "--replace", "1", "tests pass", "--run", "2"]);
    assert_eq!(noted, "noted 1 | decision\n");
    std::thread::sleep(std::time::Duration::from_millis(20));
    work.put("a/two.txt", "4\n");
    let noted = work.run(&["add", "decision", "late", "--run", "2"]);
    assert_eq!(
        noted,
        "noted 2 | decision | code changed since run 2: two.txt\n"
    );
}

#[cfg(unix)]
#[test]
fn a_log_that_is_only_shown_is_no_failure() {
    let work = python("shown");
    work.ash(&["run", "cat ../log"]);
    work.ash(&["run", "head -n 9 ../log; aid fail 1"]);
    work.ash(&["run", PASSES]);
    let all = work.run(&[]);
    assert!(!all.contains("failed, not run again: #1 "), "{all}");
    let args = ["add", "decision", "it was so", "--run", "1"];
    assert_eq!(work.run(&args), "noted 1 | decision\n");
}

#[test]
fn a_check_that_failed_and_did_not_run_again_stays_visible() {
    let work = python("unsolved");
    let other = "aid cat < ../log; aid fail 2";
    work.ash(&["run", CHECK]);
    work.ash(&["run", other]);
    work.ash(&["run", PASSES]);
    let all = work.run(&[]);
    let line = |run: u64, exit: u64, command: &str| {
        format!(
            "failed, not run again: #{run} a exit={exit} {command}, just now: test result: FAILED. \
             1 passed; 1 failed; finished in 0.1s; failed: reads_a (ash again {run})\n"
        )
    };
    let lines = line(2, 2, other) + &line(1, 101, CHECK);
    assert!(
        all.contains(&format!(
            ": test result: ok. 1 passed; 0 failed; finished in 0.1s\n{lines}"
        )),
        "{all}"
    );
    let json = work.json(&[]);
    assert_eq!(json["data"]["failed_before"][1]["run"], 1);

    work.put("log", GOOD);
    work.ash(&["run", "aid cat < ../log; aid fail 101"]);
    work.ash(&["run", PASSES]);
    let all = work.run(&[]);
    assert!(all.contains("failed, not run again: #2 a "), "{all}");
    assert!(!all.contains(": #1 a "), "{all}");
    work.ash(&["run", "aid fail 4"]);
    work.ash(&["run", other]);
    let all = work.run(&[]);
    assert!(!all.contains("failed, not run again"), "{all}");
    assert_eq!(work.json(&[])["data"]["failed_before"], Value::Null);
}
