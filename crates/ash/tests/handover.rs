mod common;

use std::fs;
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::{Output, Workspace, finish};
use serde_json::json;

const HEAD: &str = "[ash] where the work stands, read just now; it wins over anything older\n";
const CHECK: &str = "aid cat < ../log; aid fail 101";
const LOG: &str = "test reads_a ... FAILED\ntest reads_b ... ok\n\ntest result: FAILED. 1 passed; \
                   1 failed; finished in 0.1s\n";

fn repository() -> Workspace {
    let workspace = Workspace::new();
    workspace.put("log", LOG);
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        git.current_dir(workspace.path("a"));
        git.args(["-c", "user.name=x", "-c", "user.email=x@x.x"]);
        assert!(git.args(args).output().unwrap().status.success());
    };
    git(&["init", "--quiet"]);
    workspace.put("a/one.txt", "1\n");
    workspace.put("a/two.txt", "1\n");
    git(&["add", "--all"]);
    git(&["commit", "--quiet", "--message=x"]);
    workspace
}

fn in_a(workspace: &Workspace, args: &[&str], input: &str) -> Output {
    let mut command = workspace.command(args);
    command.current_dir(workspace.path("a"));
    finish(command, input)
}

fn said(workspace: &Workspace, args: &[&str], input: &str) -> String {
    let output = in_a(workspace, args, input);
    assert_eq!((output.exit, &*output.error), (0, ""), "{output:?}");
    output.out
}

fn hook(event: &str, session: &str, cwd: &str) -> String {
    json!({"hook_event_name": event, "source": "compact", "session_id": session, "cwd": cwd})
        .to_string()
}

#[test]
fn it_tells_where_the_work_stands() {
    let workspace = repository();
    let nothing = "[ash] nothing to hand over: no change, run, job or note\n";
    assert_eq!(said(&workspace, &["handover"], ""), nothing);

    assert_eq!(in_a(&workspace, &["run", CHECK], "").exit, 101);
    let kept = "[ash] kept for ash handover\n";
    assert_eq!(said(&workspace, &["handover", "first"], ""), kept);
    assert_eq!(
        said(&workspace, &["handover", "-"], " Fix a,\nthen b\n"),
        kept
    );
    said(&workspace, &["run", "aid cat < ../log"], "");
    said(&workspace, &["bind", "other", "../b"], "");
    workspace.put("a/one.txt", "1\n2\n");
    let text = said(&workspace, &["handover"], "");
    let a = workspace.path("a").display().to_string();
    let b = workspace.path("b").display().to_string();
    let start = format!(
        "{HEAD}next, as you wrote just now, before the last 1 run: Fix a,\nthen b\n\
         changed in {a}: 1 file, +1 -0\n  one.txt +1 -0\nlast check: #"
    );
    assert!(text.starts_with(&start), "{text}");
    assert!(text.ends_with(&format!("\nnames: @other {b}\n")), "{text}");

    let json = in_a(&workspace, &["handover", "--json"], "").json();
    assert_eq!(json["command"], "handover");
    assert_eq!(json["data"]["words"]["text"], "Fix a,\nthen b");
    assert_eq!(json["data"]["workspaces"][0]["files"][0]["path"], "one.txt");
    assert_eq!(json["data"]["slots"][0]["name"], "other");

    assert_eq!(
        said(&workspace, &["handover", ""], ""),
        "[ash] forgotten for ash handover\n"
    );
    assert!(!said(&workspace, &["handover"], "").contains("next, as you wrote"));
    said(&workspace, &["handover", "again"], "");
    said(&workspace, &["end"], "");
    assert!(!said(&workspace, &["handover"], "").contains("next, as you wrote"));
}

#[test]
fn a_result_from_before_a_change_is_marked() {
    let workspace = repository();
    assert_eq!(in_a(&workspace, &["run", CHECK], "").exit, 101);
    let two = workspace.put("a/two.txt", "2\n");
    let at = |seconds: i64| {
        let now = SystemTime::now();
        let by = Duration::from_secs(seconds.unsigned_abs());
        let time = if seconds < 0 { now - by } else { now + by };
        fs::File::options()
            .write(true)
            .open(&two)
            .unwrap()
            .set_modified(time)
            .unwrap();
        said(&workspace, &["handover"], "")
    };
    let before = at(-60);
    let line = before.lines().find(|line| line.starts_with("last check: "));
    let line = line.unwrap_or_else(|| panic!("{before}"));
    let shown = format!(
        "last check: #1 a exit=101 {CHECK}, just now: test result: FAILED. 1 passed; 1 failed; finished in 0.1s; failed: reads_a (ash log 1)"
    );
    assert_eq!(line, shown);
    let after = at(5);
    let shown = format!("{shown}; OUT OF DATE, changed since: two.txt\n");
    assert!(after.contains(&shown), "{after}");
}

#[test]
fn a_job_is_named_and_a_long_text_is_cut() {
    let workspace = repository();
    said(
        &workspace,
        &["start", "srv", "--", "aid", "sleep", "60000"],
        "",
    );
    let text = said(&workspace, &["handover"], "");
    assert!(text.contains("\njob: srv #1 running "), "{text}");
    let output = in_a(&workspace, &["handover", &"x".repeat(2001)], "");
    assert_eq!(output.exit, 125);
    assert!(output.error.contains("at most 2000 are kept"), "{output:?}");
    said(&workspace, &["handover", &"x".repeat(1900)], "");
    let short = said(&workspace, &["handover", "--max-chars", "500"], "");
    let expected = "2 lines left out; all: ash handover --max-chars 30000\n";
    assert_eq!(short, format!("{HEAD}{expected}"));
    said(&workspace, &["stop", "srv"], "");
}

#[test]
fn hooks_are_answered() {
    let workspace = repository();
    let (a, b) = (workspace.path("a"), workspace.path("b"));
    let answer = |event: &str, cwd: &std::path::Path, variable: Option<&str>| {
        let mut command = workspace.command(&["handover", "--hook"]);
        command.env_remove("CLAUDE_CODE_SESSION_ID");
        match variable {
            Some(id) => command.env("ASH_SESSION", id),
            None => command.env_remove("ASH_SESSION"),
        };
        let output = finish(command, &hook(event, "5e", cwd.to_str().unwrap()));
        assert_eq!((output.exit, &*output.error), (0, ""), "{output:?}");
        output.out
    };
    said(
        &workspace,
        &["handover", "mine", "--session", "claude-5e"],
        "",
    );
    let mine = format!("{HEAD}next, as you wrote just now: mine\n");
    assert_eq!(answer("SessionStart", &b, None), mine);
    assert_eq!(answer("SessionStart", &b, Some("test")), "");
    workspace.put("a/one.txt", "2\n");
    assert!(answer("SessionStart", &a, Some("test")).contains("\n  one.txt +1 -1\n"));
    assert_eq!(answer("PreCompact", &a, None), "");
    assert_eq!(answer("Stop", &a, None), "");
    let output = in_a(&workspace, &["handover", "--hook"], "no JSON");
    assert_eq!(output.exit, 125);
    assert!(output.error.contains("--hook reads the input of a hook"));
}

#[test]
fn notes_come_along_while_they_hold() {
    let workspace = repository();
    let session = format!("handover-{}", std::process::id());
    let ard = |args: &[&str]| {
        let mut ard = Command::new("ard");
        ard.args(args).current_dir(workspace.path("a"));
        ard.env("ASH_SESSION", &session)
            .env("XDG_STATE_HOME", workspace.path("state"));
        let output = ard.output().expect("ard of target/debug is on PATH");
        assert!(output.status.success(), "{output:?}");
    };
    ard(&["note", "add", "one.txt:1", "holds a number"]);
    let show = || said(&workspace, &["handover", "--session", &session], "");
    let text = show();
    assert!(
        text.ends_with("\nnote one.txt:1: holds a number\n"),
        "{text}"
    );
    workspace.put("b/two.txt", "2\n");
    said(
        &workspace,
        &["bind", "lib", "../b", "--session", &session],
        "",
    );
    ard(&["note", "add", "../b/two.txt:1", "in the other one"]);
    let text = show();
    assert!(
        text.contains("\nnote @lib/two.txt:1: in the other one\n"),
        "{text}"
    );
    workspace.put("a/one.txt", "9\n");
    let text = show();
    let outdated = "\n1 note about code that has changed: ard note list\n";
    assert!(text.contains(outdated), "{text}");
}

#[test]
fn work_in_other_repositories_is_found_without_names() {
    let workspace = repository();
    assert_eq!(in_a(&workspace, &["run", CHECK], "").exit, 101);
    workspace.put("a/one.txt", "1\n2\n");
    let a = workspace.path("a").display().to_string();
    let changed = format!("changed in {a}: 1 file, +1 -0\n  one.txt +1 -0\n");
    for dir in ["", "b"] {
        let mut command = workspace.command(&["handover"]);
        command.current_dir(workspace.path(dir));
        let text = finish(command, "").out;
        assert!(text.contains(&changed), "{dir}: {text}");
        assert!(text.contains("last check: #1 a exit=101 "), "{dir}: {text}");
    }
}
