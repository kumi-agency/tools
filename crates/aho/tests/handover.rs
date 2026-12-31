mod common;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use common::repo::Repo;
use common::{aho, directory, finish, isolate, json_error, printed, real, text};
use serde_json::{Value, json};

const HEAD: &str = "[aho] where the work stands, read just now; it wins over anything older\n";
const CHECK: &str = "aid cat < ../log; aid fail 101";
const LOG: &str = "test reads_a ... FAILED\ntest reads_b ... ok\n\ntest result: FAILED. 1 passed; \
                   1 failed; finished in 0.1s\n";

struct Work {
    root: PathBuf,
}

impl Drop for Work {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

impl Work {
    fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("aho-{test}-{}", std::process::id()));
        for folder in ["a", "b", "tmp"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let root = real(&root);
        let repo = Repo {
            root: root.join("a"),
        };
        repo.run("git", &["init", "--quiet", "--initial-branch=main"]);
        repo.write("one.txt", "1\n");
        repo.write("two.txt", "1\n");
        repo.run("git", &["add", "--all"]);
        repo.run("git", &["commit", "--quiet", "--message=x"]);
        let work = Self { root };
        work.put("log", LOG);
        work
    }

    fn path(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.root.clone(), |path, part| path.join(part))
    }

    fn shown(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }

    fn put(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    fn prepare(&self, command: &mut Command, dir: &str) {
        isolate(command);
        command
            .current_dir(self.path(dir))
            .env("ASH_SESSION", "one")
            .env("ARD_STATE_DIR", self.path("state/ard"))
            .env("AHO_STATE_DIR", self.path("state/aho"));
        for name in ["TMPDIR", "TMP", "TEMP"] {
            command.env(name, self.path("tmp"));
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = aho(args);
        self.prepare(&mut command, "a");
        command
    }

    fn call(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn run(&self, args: &[&str]) -> String {
        printed(&self.call(args), args)
    }

    fn json(&self, args: &[&str]) -> Value {
        let json = self.run(&[args, &["--json"]].concat());
        serde_json::from_str(&json).unwrap()
    }

    fn given(&self, args: &[&str], input: &str) -> Output {
        finish(self.command(args), input)
    }

    fn fails(&self, args: &[&str], code: &str, message: &str) {
        let json = json_error(&self.call(&[args, &["--json"]].concat()), code);
        let found = json["error"]["message"].as_str().unwrap();
        assert!(found.contains(message), "{found}");
    }

    fn ash(&self, args: &[&str]) -> Output {
        let mut command = Command::new("ash");
        command.args(args);
        self.prepare(&mut command, "a");
        finish(command, "")
    }

    fn state(&self) -> PathBuf {
        self.path("state/aho/sessions/one.json")
    }
}

#[test]
fn it_tells_where_the_work_stands() {
    let work = Work::new("stands");
    let nothing = "[aho] nothing to hand over: no entry, change, run, job or note\n";
    assert_eq!(work.run(&[]), nothing);
    assert!(!work.path("state/aho").exists(), "reading writes nothing");

    assert_eq!(work.ash(&["run", CHECK]).status.code(), Some(101));
    assert_eq!(work.run(&["add", "next", "first"]), "noted 1 | next\n");
    let output = work.given(&["add", "decision", "-"], " Fix a,\nthen b\n");
    assert_eq!(printed(&output, &[]), "noted 2 | decision\n");
    std::thread::sleep(Duration::from_millis(20));
    work.ash(&["run", "aid cat < ../log"]);
    work.ash(&["bind", "other", "../b"]);
    work.put("a/one.txt", "1\n2\n");
    let all = work.run(&[]);
    let (a, b) = (work.shown("a"), work.shown("b"));
    let start = format!(
        "{HEAD}written just now, before the last 1 run; changed since: one.txt\n\
         next\n  1 first\ndecision\n  2 Fix a,\n    then b\n\
         changed in {a}: 1 file, +1 -0\n  one.txt +1 -0\nlast check: #"
    );
    assert!(all.starts_with(&start), "{all}");
    assert!(all.ends_with(&format!("\nnames: @other {b}\n")), "{all}");

    let json = work.json(&[]);
    let data = &json["data"];
    assert_eq!(json["command"], "handover");
    assert_eq!(data["session"], "one");
    assert_eq!(data["session_source"], "env");
    assert_eq!(data["entries"][1]["text"], "Fix a,\nthen b");
    assert_eq!(data["changed_since"], json!(["one.txt"]));
    assert_eq!(data["runs_since"], 1);
    assert_eq!(data["workspaces"][0]["files"][0]["path"], "one.txt");
    assert_eq!(data["slots"][0]["name"], "other");
    work.ash(&["end"]);
}

#[test]
fn steps_are_done_one_by_one() {
    let work = Work::new("steps");
    work.run(&["add", "next", "a"]);
    work.run(&["add", "next", "b\nand more"]);
    work.run(&["add", "rule", "c"]);
    assert_eq!(work.run(&["done", "2"]), "done 2 | 1 next left\n");
    let all = "written just now\nrule\n  3 c\nnext\n  1 a\ndone: 2 b and more\n";
    assert_eq!(work.run(&[]), format!("{HEAD}{all}"));
    work.fails(&["done", "1", "3"], "usage", "3 is a 'rule'");
    work.fails(&["done", "1", "9"], "not_found", "has no entry 9");
    work.fails(&["done", "n1"], "usage", "n1 is a note");
    assert_eq!(work.run(&[]), format!("{HEAD}{all}"), "all or nothing");

    assert_eq!(
        work.run(&["add", "--replace", "2", "again"]),
        "noted 2 | next\n"
    );
    work.run(&["add", "--replace", "3", "decision", "d"]);
    assert_eq!(work.run(&["show", "3"]), "decision\n  3 d\n");
    work.fails(&["add", "--replace", "7", "x"], "not_found", "no entry 7");
    assert_eq!(work.run(&["rm", "2", "3"]), "removed 2, 3\n");
    work.fails(&["rm", "1", "3"], "not_found", "has no entry 3");
    assert_eq!(work.run(&["add", "failed", "x"]), "noted 4 | failed\n");
    let all = "written just now\nnext\n  1 a\nfailed\n  4 x\n";
    assert_eq!(work.run(&[]), format!("{HEAD}{all}"));
}

#[test]
fn several_are_written_together_or_not_at_all() {
    let work = Work::new("together");
    let good = "rule: no comments: never\n\ndecision: below HOME,\n  as it is emptied\nnext:x\n\
                {\"path\":\"one.txt:1\",\"text\":\"a number\"}\n\
                {\"kind\":\"failed\",\"text\":\"y\"}\n\
                {\"kind\":\"note\",\"path\":\"two.txt\",\"start\":1,\"text\":\"z\"}\n";
    let noted = printed(&work.given(&["add", "-"], good), &[]);
    assert_eq!(
        noted,
        "noted 1 | rule\nnoted 2 | decision\nnoted 3 | next\nnoted 4 | failed\n\
         noted n1 | one.txt:1 lines\nnoted n2 | two.txt:1 lines\n"
    );
    let before = work.run(&[]);
    assert!(
        before.contains("  2 below HOME,\n    as it is emptied\n"),
        "{before}"
    );
    for (bad, message) in [
        ("todo: x", "line 9, so nothing was noted: it does not start"),
        ("next:", "line 9, so nothing was noted: the text is empty"),
        ("note: x", "a note is an object"),
        ("{\"replace\":\"9\",\"text\":\"x\"}", "has no entry 9"),
        ("{\"kind\":\"todo\",\"text\":\"x\"}", "no kind 'todo'"),
        (
            "{\"kind\":\"next\",\"path\":\"a\",\"text\":\"x\"}",
            "only a note has a place",
        ),
        (
            "{\"path\":\"none.rs:1\",\"text\":\"x\"}",
            "line 9, so nothing was noted: cannot read",
        ),
        ("{", "line 9, so nothing was noted: it is no entry or note"),
    ] {
        let output = work.given(&["add", "-"], &(good.to_owned() + bad));
        assert_ne!(output.status.code(), Some(0), "{bad}");
        let errors = text(&output.stderr);
        assert!(errors.contains(message), "{bad}: {errors}");
        assert_eq!(work.run(&[]), before, "{bad}");
    }
    let output = work.given(&["add", "-"], "{\"replace\":\"3\",\"text\":\"new\"}");
    assert_eq!(printed(&output, &[]), "noted 3 | next\n");
    assert_eq!(work.run(&["rm", "1", "n1"]), "removed 1, n1\n");
    work.fails(&["rm", "2", "n1"], "not_found", "there is no note n1");
    let all = work.run(&[]);
    assert!(all.contains("  2 below") && !all.contains("n1"), "{all}");
}

#[test]
fn what_is_too_long_is_refused_and_nothing_is_lost() {
    let work = Work::new("long");
    let long = "字".repeat(2001);
    work.fails(&["add", "next", &long], "usage", "has 2001 characters");
    work.run(&["add", "next", &long[3..]]);
    work.run(&["add", "rule", &long[3..]]);
    let before = work.run(&[]);
    assert!(before.matches(&long[3..]).count() == 2, "never cut short");
    let message = "would have 4001 characters, and at most 4000 are kept";
    work.fails(&["add", "next", "x"], "usage", message);
    assert_eq!(work.run(&[]), before);
    work.run(&["done", "1"]);
    work.run(&["add", "next", "x"]);

    work.put("a/one.txt", "2\n");
    let short = work.run(&["--max-chars", "50"]);
    assert!(short.contains(&long[3..]), "{short}");
    assert!(
        short.ends_with("3 lines left out; all: aho --max-chars 30000\n"),
        "{short}"
    );
}

#[test]
fn what_cannot_be_kept_is_explained() {
    let work = Work::new("refused");
    for (args, message) in [
        (&["add", "x"][..], "the kind is missing"),
        (&["add", "next"], "the text is missing"),
        (&["add", "next", "two", "words"], "one argument, in quotes"),
        (&["add", "next", " "], "the text is empty"),
        (&["add", "next", "x", "--line", "3"], "--line is for notes"),
        (&["add", "next", "-x"], "put '--' before a text"),
        (&["add", "one.txt:1", "x"], "aho add note one.txt:1 x"),
        (&["add", "--replace", "x", "y"], "'x' is no number"),
        (
            &["add", "--replace", "n1", "next", "y"],
            "cannot become a 'next'",
        ),
        (&["add", "--replace", "1", "note", "y"], "1 is no note"),
        (&["note", "list"], "there is no 'aho note'; use: aho notes"),
        (&["handover", "x"], "use: aho add next x"),
        (&["xyz"], "unrecognized subcommand 'xyz'"),
        (&["--session", "a", "--session", "b"], "only 'aho notes'"),
        (&["--session", "../x"], "invalid value '../x'"),
    ] {
        work.fails(args, "usage", message);
    }
    assert!(!work.state().exists());
}

#[test]
fn entries_outlive_the_session_of_ash() {
    let work = Work::new("outlive");
    work.run(&["add", "next", "go on"]);
    work.ash(&["start", "srv", "--", "aid", "sleep", "60000"]);
    work.ash(&["bind", "other", "../b"]);
    let all = work.run(&[]);
    assert!(all.contains("\njob: srv #1 running "), "{all}");
    std::thread::sleep(Duration::from_millis(1100));
    let mut command = work.command(&[]);
    command.env("ASH_SESSION_TTL", "1s");
    let expired = printed(&command.output().unwrap(), &[]);
    let line = format!(
        "\nthe session of ash was not used for 1.0s and has expired; stopped: srv #1; names that are \
         gone: @other {}\n",
        work.shown("b")
    );
    assert!(expired.contains(&line), "{expired}");
    assert!(expired.contains("\n  1 go on\n"), "{expired}");
    work.ash(&["end"]);
    let ended = work.run(&[]);
    let left = "written just now, before the last 1 run\nnext\n  1 go on\n";
    assert_eq!(ended, format!("{HEAD}{left}"));
}

#[test]
fn a_result_from_before_a_change_is_marked() {
    let work = Work::new("stale");
    assert_eq!(work.ash(&["run", CHECK]).status.code(), Some(101));
    work.put("a/two.txt", "2\n");
    let at = |seconds: i64| {
        let now = SystemTime::now();
        let by = Duration::from_secs(seconds.unsigned_abs());
        let time = if seconds < 0 { now - by } else { now + by };
        let two = fs::File::options().write(true).open(work.path("a/two.txt"));
        two.unwrap().set_modified(time).unwrap();
        work.run(&[])
    };
    let before = at(-60);
    let line = before.lines().find(|line| line.starts_with("last check: "));
    let line = line.unwrap_or_else(|| panic!("{before}"));
    let shown = format!(
        "last check: #1 a exit=101 {CHECK}, just now: test result: FAILED. 1 passed; 1 failed; \
         finished in 0.1s; failed: reads_a (ash log 1)"
    );
    assert_eq!(line, shown);
    let after = at(5);
    let shown = format!("{shown}; OUT OF DATE, changed since: two.txt\n");
    assert!(after.contains(&shown), "{after}");
}

#[test]
fn notes_come_along_while_they_hold() {
    let work = Work::new("notes");
    work.run(&["add", "note", "one.txt:1", "holds a number"]);
    let all = work.run(&[]);
    assert!(
        all.ends_with("\nnote n1 one.txt:1: holds a number\n"),
        "{all}"
    );
    work.put("b/two.txt", "2\n");
    work.ash(&["bind", "lib", "../b"]);
    work.run(&["add", "note", "../b/two.txt:1", "in the other one"]);
    let all = work.run(&[]);
    assert!(
        all.contains("\nnote n2 @lib/two.txt:1: in the other one\n"),
        "{all}"
    );
    let noted = work.run(&["add", "note", "@lib/two.txt:1", "again"]);
    assert!(noted.starts_with("noted n3 | @lib/two.txt:1 "), "{noted}");
    let notes = work.run(&["notes"]);
    assert!(notes.contains("\nn2 @lib/two.txt:1 "), "{notes}");
    work.run(&["rm", "n3"]);
    let missing = ["add", "note", "@lib/three.txt:1", "x"];
    let missing = work.command(&missing).output().unwrap();
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(error.contains("'@lib/three.txt'"), "{error}");
    work.put("a/one.txt", "9\n");
    let all = work.run(&["--session", "one"]);
    let outdated = "\n1 note about code that has changed: aho --session one notes\n";
    assert!(all.contains(outdated), "{all}");
}

#[test]
fn work_in_other_repositories_is_found_without_names() {
    let work = Work::new("other");
    assert_eq!(work.ash(&["run", CHECK]).status.code(), Some(101));
    work.put("a/one.txt", "1\n2\n");
    let changed = format!(
        "changed in {}: 1 file, +1 -0\n  one.txt +1 -0\n",
        work.shown("a")
    );
    for dir in ["", "b"] {
        let mut command = work.command(&[]);
        command.current_dir(work.path(dir));
        let all = printed(&command.output().unwrap(), &[]);
        assert!(all.contains(&changed), "{dir}: {all}");
        assert!(all.contains("last check: #1 a exit=101 "), "{dir}: {all}");
    }
    let there = work.run(&["-C", "../b"]);
    assert!(there.contains(&changed), "{there}");
    work.ash(&["bind", "first", "."]);
    let named = work.run(&["-C", "../b"]);
    let changed = "\nchanged in @first: 1 file, +1 -0\n  one.txt +1 -0\n";
    assert!(named.contains(changed), "{named}");
}

#[test]
fn the_lines_of_a_new_file_are_in_the_sum() {
    let work = Work::new("new-file");
    work.put("a/new.txt", "1\n2\n3\n");
    let all = work.run(&[]);
    let changed = format!("changed in {}: 1 file, +3 -0\n", work.shown("a"));
    assert!(all.contains(&changed), "{all}");
    work.put("a/one.txt", "1\n2\n");
    let all = work.run(&[]);
    let changed = format!("changed in {}: 2 files, +4 -0\n", work.shown("a"));
    assert!(all.contains(&changed), "{all}");
}

#[test]
fn another_session_is_named_but_not_taken_over() {
    let work = Work::new("sessions");
    work.run(&["add", "next", "of one"]);
    let other = work.run(&["--session", "two"]);
    let line = "this session has no entries; those of another one about this place, written just \
                now: aho --session one\n";
    let nothing = "[aho] nothing to hand over: no entry, change, run, job or note\n";
    assert_eq!(other, format!("{nothing}{line}"));
    assert!(work.run(&["--session", "one"]).contains("\n  1 of one\n"));
    work.run(&["add", "next", "of two", "--session", "two"]);
    let other = work.run(&["--session", "two"]);
    assert!(other.ends_with("next\n  1 of two\n"), "{other}");
    let mut command = work.command(&["--session", "three"]);
    command.current_dir(work.path("b"));
    let elsewhere = printed(&command.output().unwrap(), &[]);
    assert!(!elsewhere.contains("another one"), "{elsewhere}");
}

#[test]
fn no_entry_is_lost_if_many_are_written_at_once() {
    let work = Work::new("many");
    std::thread::scope(|scope| {
        for writer in 0..10 {
            let work = &work;
            scope.spawn(move || {
                for n in 0..20 {
                    work.run(&["add", "next", &format!("{writer}.{n}")]);
                }
            });
        }
    });
    let all = work.json(&[]);
    let entries = all["data"]["entries"].as_array().unwrap();
    let count = |key: &str| {
        let mut found: Vec<String> = entries.iter().map(|one| one[key].to_string()).collect();
        found.sort();
        found.dedup();
        found.len()
    };
    assert_eq!((entries.len(), count("id"), count("text")), (200, 200, 200));
}

#[test]
fn entries_are_closed_to_others_and_expire() {
    let work = Work::new("expire");
    work.run(&["add", "next", "x"]);
    let mut kept: Value = serde_json::from_slice(&fs::read(work.state()).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(work.state()), 0o600);
        assert_eq!(mode(work.path("state/aho")), 0o700);
        assert_eq!(mode(work.path("state/aho/sessions")), 0o700);
    }
    let write = |value: &Value| fs::write(work.state(), value.to_string()).unwrap();
    let written = kept["written_at_ms"].as_u64().unwrap();
    kept["written_at_ms"] = json!(written - 29 * 24 * 60 * 60 * 1000);
    write(&kept);
    assert!(work.run(&[]).contains("  1 x\n"));
    kept["written_at_ms"] = json!(written - 31 * 24 * 60 * 60 * 1000);
    write(&kept);
    assert!(work.run(&[]).starts_with("[aho] nothing to hand over"));
    kept["schema"] = json!(2);
    write(&kept);
    work.fails(&[], "io", "it is from a newer version of aho");
    work.fails(&["add", "next", "y"], "io", "newer version");
    fs::write(work.state(), "{").unwrap();
    work.fails(&["add", "next", "y"], "io", "cannot read");
    assert_eq!(fs::read(work.state()).unwrap(), b"{");
}

#[test]
fn only_the_last_steps_that_were_done_are_kept() {
    let work = Work::new("done");
    for n in 1..=25 {
        work.run(&["add", "next", &format!("step {n}")]);
        work.run(&["done", &n.to_string()]);
    }
    let all = work.run(&[]);
    let done: Vec<&str> = all.lines().skip(1).collect();
    let expected = (21..=25).rev().map(|n| format!("done: {n} step {n}"));
    assert_eq!(done, expected.collect::<Vec<_>>());
    let entries = &work.json(&[])["data"]["entries"];
    assert_eq!(entries.as_array().unwrap().len(), 20);
}

#[test]
fn a_text_of_ash_handover_is_still_shown() {
    let work = Work::new("words");
    work.ash(&["bind", "other", "../b"]);
    let folder = fs::read_dir(work.path("tmp")).unwrap().flatten();
    let mut folders = folder.map(|entry| entry.path().join("one/session.json"));
    let file = folders.find(|path| path.is_file()).unwrap();
    let mut state: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["words"] = json!({"text": "the docs", "written_at_ms": 1, "before_run": 1});
    fs::write(&file, state.to_string()).unwrap();
    let all = work.run(&[]);
    assert!(
        all.contains("\nnext, as you wrote with ash handover "),
        "{all}"
    );
    assert!(all.contains(" ago: the docs\n"), "{all}");
}

#[test]
fn notes_of_ard_0_3_0_are_still_there() {
    let work = Work::new("early");
    let root = directory("handover_early_root");
    let root = real(&root);
    fs::write(root.join("a.rs"), "fn open_file() {}\n\nfn last() {}\n").unwrap();
    let mut note: Value = serde_json::from_str(include_str!("formats/note-0.3.0.json")).unwrap();
    note["root"] = json!(root.to_str().unwrap());
    let folder = work.path("state/ard/notes/one");
    fs::create_dir_all(&folder).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in ["state/ard", "state/ard/notes", "state/ard/notes/one"] {
            fs::set_permissions(work.path(name), fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    fs::write(folder.join("n7.json"), note.to_string()).unwrap();
    let list = work.json(&["notes"]);
    let found = &list["data"]["notes"][0];
    assert_eq!(
        (&found["id"], &found["state"], &found["text"]),
        (&json!("n7"), &json!("same"), &json!("an early one"))
    );
    work.run(&["add", "--replace", "n7", "a new one"]);
    let noted = work.run(&["add", "note", "one.txt:1", "x"]);
    assert!(noted.starts_with("noted n8 "), "{noted}");
    assert_eq!(work.run(&["rm", "n7"]), "removed n7\n");
}
