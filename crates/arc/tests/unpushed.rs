mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::{Bench, Output, finish, put, symlink};
use serde_json::json;

const HINT: &str = "changed here since the last push";

fn workspace(bench: &Bench, name: &str) {
    let dir = bench.near.join(name);
    put(&dir, ".gitignore", "*.log\nout/\n");
    put(&dir, "a.py", name);
    put(&dir, "src/b.py", "b");
    let mut git = Command::new("git");
    git.args(["init", "-q"]).arg(&dir);
    finish(git).ok();
}

fn arc(bench: &Bench, dir: &str, args: &[&str]) -> Output {
    let mut command = bench.command(args);
    command.current_dir(bench.near.join(dir));
    finish(command)
}

fn push(bench: &Bench, dir: &str, rest: &[&str]) -> Output {
    arc(bench, dir, &[&["push", "."], rest].concat())
}

fn cat(bench: &Bench, dir: &str, there: &str, rest: &[&str]) -> Output {
    let call = ["run", "-n", "box", "-C", there];
    arc(
        bench,
        dir,
        &[&call[..], rest, &["--", "cat", "a.py"]].concat(),
    )
}

#[test]
fn what_was_not_pushed_is_named() {
    let bench = Bench::new();
    workspace(&bench, "web");
    push(&bench, "web", &["box:web"]).ok();
    let clean = cat(&bench, "web", "web", &[]).ok();
    assert_eq!(clean.error, "");

    put(&bench.near, "web/a.py", "newer");
    let one = cat(&bench, "web", "web", &[]).ok();
    assert_eq!(
        one.error,
        "[arc] 1 file changed here since the last push to box: a.py; to send it: arc push . \
         box:web\n"
    );
    assert!(one.out.ends_with("\nweb\n"), "{one:?}");
    put(&bench.near, "web/new/c.py", "");
    put(&bench.near, "web/d.py", "");
    fs::remove_file(bench.near.join("web/src/b.py")).unwrap();
    let failing = ["run", "-n", "box", "-C", "web", "--", "false"];
    arc(&bench, "web", &failing)
        .failed(1)
        .says("4 files changed here")
        .says(": a.py, d.py, new/c.py and 1 more; to send them: ");
    let start = ["start", "box:srv", "-C", "web", "--", "cat", "a.py"];
    arc(&bench, "web", &start).says("4 files changed here");

    let json = cat(&bench, "web", "web", &["--json"]).ok();
    assert_eq!(json.error, "");
    let expected = json!([{
        "nodes": ["box"],
        "count": 4,
        "files": ["a.py", "d.py", "new/c.py", "src/b.py"],
        "push": [["arc", "push", ".", "box:web"]],
    }]);
    assert_eq!(json.json()["data"]["not_pushed"], expected);

    push(&bench, "web", &["box:web", "--dry-run"]).ok();
    cat(&bench, "web", "web", &[]).ok().says(HINT);
    push(&bench, "web", &["box:web"]).ok();
    let clean = cat(&bench, "web", "web", &["--json"]).ok();
    assert!(clean.json()["data"].get("not_pushed").is_none());
}

#[test]
fn what_a_push_would_leave_alone_has_not_changed() {
    let bench = Bench::new();
    workspace(&bench, "web");
    let web = bench.near.join("web");
    put(&web, "docs/x.md", "1");
    put(&web, "out/kept", "1");
    let options = ["box:web", "--exclude", "docs/", "--include", "out/kept"];
    push(&bench, "web", &options).ok();
    let quiet = || cat(&bench, "web", "web", &[]).ok().never_says(HINT);
    quiet();
    put(&web, "docs/x.md", "2");
    put(&web, "docs/new.md", "2");
    put(&web, "x.log", "2");
    put(&web, "out/other", "2");
    let later = SystemTime::now() + Duration::from_secs(5);
    let file = fs::File::options().write(true).open(web.join("a.py"));
    file.unwrap().set_modified(later).unwrap();
    quiet();
    put(&web, "out/kept", "2");
    cat(&bench, "web", "web", &[]).ok().says(&format!(
        "1 file {HINT} to box: out/kept; to send it: arc push . box:web --include out/kept \
         --exclude docs/"
    ));
    put(&web, "out/kept", "1");

    put(&web, "src/b.py", "2");
    put(&web, ".gitignore", "*.log\nout/\n/src\n");
    cat(&bench, "web", "web", &[])
        .ok()
        .says(&format!("1 file {HINT} to box: .gitignore;"));
}

#[test]
fn only_what_was_pushed_from_here_counts() {
    let bench = Bench::new();
    workspace(&bench, "web");
    workspace(&bench, "other");
    push(&bench, "web", &["box:w/web"]).ok();
    push(&bench, "web/src", &["box:w/web/inner"]).ok();
    put(&bench.near, "web/a.py", "newer");
    let run = |dir: &str, there: &str| {
        let call = ["run", "-n", "box", "-C", there, "--", "true"];
        arc(&bench, dir, &call).ok()
    };
    let far = bench.far.join("w/web");
    for there in [
        "w/web",
        "./w/web/",
        "w/web/src",
        "~/w/web",
        far.to_str().unwrap(),
    ] {
        run("web", there).says("arc push . box:w/web\n");
    }
    run("web/src", "w/web").says(&format!(
        "arc push {} box:w/web\n",
        common::quoted(bench.near.join("web").to_str().unwrap())
    ));
    for there in ["w", ".", "~", "w/web/inner"] {
        run("web", there).never_says(HINT);
    }
    run("other", "w/web").never_says(HINT);
    run("", "w/web").never_says(HINT);

    arc(&bench, "web", &["push", "a.py", "box:w/web/a.py"]).ok();
    run("web", "w/web").never_says(HINT);
    arc(&bench, "web", &["push", "a.py", "box:conf/"]).ok();
    put(&bench.near, "web/a.py", "newest");
    run("web", "conf").never_says(HINT);
    run("web", "w/web").says(HINT);

    fs::rename(bench.near.join("web"), bench.near.join("moved")).unwrap();
    run("moved", "w/web").never_says(HINT);
    arc(&bench, "", &["push", "other", "box:api"]).ok();
    fs::remove_dir_all(bench.near.join("other")).unwrap();
    run("", "api").never_says(HINT);
    fs::create_dir(bench.near.join("other")).unwrap();
    run("", "api").never_says(HINT);
}

#[test]
fn nodes_that_lack_the_same_share_a_line() {
    let mut bench = Bench::new();
    bench.add("arm", "");
    bench.add("gpu", "");
    workspace(&bench, "web");
    for node in ["box:web", "arm:web"] {
        push(&bench, "web", &[node]).ok();
    }
    put(&bench.near, "web/a.py", "newer");
    push(&bench, "web", &["gpu:web"]).ok();
    let all = ["run", "--all", "-C", "web", "--", "true"];
    let ran = arc(&bench, "web", &all).ok();
    assert_eq!(
        ran.error,
        "[arc] 1 file changed here since the last push to arm and box: a.py; to send it: arc \
         push . arm:web, and likewise for box\n"
    );
    bench.other("arm").gate.close();
    let ran = arc(&bench, "web", &all).failed(125);
    assert!(ran.error.contains("push to box: a.py"), "{ran:?}");
}

#[test]
fn a_script_that_goes_along_is_not_missing() {
    let bench = Bench::new();
    workspace(&bench, "web");
    push(&bench, "web", &["box:web"]).ok();
    put(&bench.near, "web/fix.sh", "echo fixed");
    let run = ["run", "-n", "box", "-C", "web", "--script", "fix.sh"];
    arc(&bench, "web", &run).ok().says("fixed").never_says(HINT);
    put(&bench.near, "web/a.py", "newer");
    arc(&bench, "web", &run).ok().says("1 file changed");
}

#[test]
fn a_file_that_never_rests_is_named_only_twice() {
    let bench = Bench::new();
    workspace(&bench, "web");
    let mut count = 0;
    let mut change = |name: &str| {
        count += 1;
        put(&bench.near, &format!("web/{name}"), count.to_string());
    };
    let push = || push(&bench, "web", &["box:web"]).ok();
    let run = || cat(&bench, "web", "web", &[]).ok();
    for _ in 0..2 {
        push();
        change("built.js");
        run().says("built.js");
        run().says("built.js");
    }
    push();
    change("built.js");
    run().never_says(HINT);
    change("a.py");
    run().says("1 file").says("a.py").never_says("built.js");
    push();
    run().never_says(HINT);
    change("built.js");
    run().says("built.js");
}

#[test]
fn files_of_somebody_else_do_not_run() {
    let bench = Bench::new();
    workspace(&bench, "web");
    workspace(&bench, "fix");
    push(&bench, "web", &["box:web"]).ok();
    cat(&bench, "fix", "web", &[]).ok();
    push(&bench, "fix", &["box:web"])
        .failed(125)
        .says("push into another place, such as box:@, and run there");
    push(&bench, "fix", &["box:web", "--force"]).ok();
    put(&bench.near, "web/a.py", "newer");
    let fix = bench.near.join("fix");
    let first = format!(
        "the files in {} are not from your last push any more, but from {} on ",
        bench.far.join("web").display(),
        fix.display()
    );
    for there in ["web", "web/src"] {
        let refused = cat(&bench, "web", there, &[])
            .failed(125)
            .says("nothing was run")
            .says(&first)
            .says("\nto put yours there again: arc push . box:web --force\n")
            .says("\nto keep both: arc push . box:@, and run with -C @\n")
            .says("\nto run it all the same: --any-source\n")
            .never_says(HINT);
        assert_eq!(refused.out, "");
    }
    let start = ["start", "box:srv", "-C", "web", "--", "touch", "ran"];
    arc(&bench, "web", &start).failed(125);
    assert!(!bench.far.join("web/ran").exists());
    let json = cat(&bench, "web", "web", &["--json"]).failed(125).json();
    assert_eq!(json["error"]["code"], "conflict");

    let ran = cat(&bench, "web", "web", &["--any-source"]).ok();
    assert!(
        ran.out.ends_with("\nfix\n") && ran.error.is_empty(),
        "{ran:?}"
    );
    cat(&bench, "fix", "web", &[]).ok().says("fix");
    cat(&bench, "", "web", &[]).ok().says("fix");
    cat(&bench, "web", ".", &[]).failed(1);
    push(&bench, "web", &["box:web", "--force"]).ok();
    cat(&bench, "web", "web", &[]).ok().says("newer");
    cat(&bench, "fix", "web", &[]).failed(125);
}

#[test]
fn another_machine_is_somebody_else() {
    let bench = Bench::new();
    workspace(&bench, "web");
    push(&bench, "web", &["box:web"]).ok();
    let client = bench.near.join(".local/state/arc/client.json");
    let own = fs::read(&client).unwrap();
    let pushed = bench.near.join(".local/state/arc/pushed");
    let away = bench.near.join("away");
    fs::write(&client, "\"0123456789abcdef0123456789abcdef\"").unwrap();
    fs::rename(&pushed, &away).unwrap();
    put(&bench.near, "web/a.py", "theirs");
    push(&bench, "web", &["box:web", "--force"]).ok();
    fs::write(&client, own).unwrap();
    fs::remove_dir_all(&pushed).unwrap();
    fs::rename(&away, &pushed).unwrap();
    cat(&bench, "web", "web", &[]).failed(125);
}

#[test]
fn the_same_files_may_come_from_anywhere() {
    let bench = Bench::new();
    for name in ["web", "fix"] {
        workspace(&bench, name);
        put(&bench.near, &format!("{name}/a.py"), "same");
    }
    push(&bench, "web", &["box:web"]).ok();
    push(&bench, "fix", &["box:web", "--force"]).ok();
    cat(&bench, "web", "web", &[]).ok();
    push(&bench, "web", &["box:api"]).ok();
    push(&bench, "fix", &["box:api"]).ok().says("are the same");
    cat(&bench, "fix", "api", &[]).ok();
    put(&bench.near, "web/a.py", "newer");
    push(&bench, "web", &["box:api"]).ok();
    cat(&bench, "fix", "api", &[]).failed(125);
}

#[test]
fn one_workspace_stays_the_same_by_each_of_its_ways() {
    let bench = Bench::new();
    workspace(&bench, "web");
    push(&bench, "web", &["box:web"]).ok();
    symlink(bench.near.join("web"), bench.near.join("link")).unwrap();
    push(&bench, "link", &["box:web"]).ok();
    put(&bench.near, "web/a.py", "newer");
    cat(&bench, "link", "web", &[]).ok().says(HINT);
    let other = ["--session", "other"];
    push(&bench, "web", &[&["box:web"], &other[..]].concat()).ok();
    cat(&bench, "web", "web", &[]).ok().never_says(HINT);

    workspace(&bench, "fix");
    arc(&bench, "web", &["push", "../fix", "box:web", "--force"]).ok();
    cat(&bench, "web", "web", &[]).ok().says("fix");
    cat(&bench, "web", "web", &other).failed(125);

    fs::rename(bench.near.join("web"), bench.near.join("moved")).unwrap();
    cat(&bench, "moved", "web", &other).ok();
    push(&bench, "moved", &["box:web", "--force"]).ok();
    cat(&bench, "moved", "web", &[]).ok().says("newer");
}

#[test]
fn a_record_that_is_damaged_or_newer_stops_nothing() {
    let bench = Bench::new();
    workspace(&bench, "web");
    push(&bench, "web", &["box:web"]).ok();
    put(&bench.near, "web/a.py", "newer");
    let list = bench.near.join(".local/state/arc/pushed/box.json");
    for text in ["{", r#"{"schema":99,"pushes":{}}"#] {
        fs::write(&list, text).unwrap();
        cat(&bench, "web", "web", &[]).ok().never_says(HINT);
        push(&bench, "web", &["box:web"]).ok();
    }
    let kept = fs::read_to_string(&list).unwrap();
    assert!(Path::new(&list).exists() && kept.contains("99"), "{kept}");
}
