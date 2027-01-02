mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use common::{Bench, Output, finish, put};
use serde_json::json;

const ASH: &str = r#"#!/bin/sh
if [ "$*" = --version ]; then echo "ash 0.1.0"; exit; fi
exec cat "$(dirname "$0")/said/$*"
"#;

fn program(bench: &Bench, text: &str) {
    common::program(&bench.near.join("bin"), "ash", text);
}

fn say(bench: &Bench, id: Option<&str>, names: &[(&str, &Path)]) {
    let slot = |(name, dir): &(&str, &Path)| json!({ "name": name, "dir": dir, "env": [] });
    let slots: Vec<_> = names.iter().map(slot).collect();
    let data = json!({ "session": id.unwrap_or("here"), "slots": slots, "expired": null });
    answer(bench, id, &json!({ "data": data, "error": null }));
}

fn answer(bench: &Bench, id: Option<&str>, answer: &serde_json::Value) {
    let option = id.map_or(String::new(), |id| format!(" --session={id}"));
    let name = format!("bin/said/status --json{option}");
    put(&bench.near, &name, answer.to_string());
}

fn bench() -> (Bench, PathBuf) {
    let bench = Bench::new();
    let web = bench.near.join("project/web");
    put(&web, "src/a.rs", "a");
    put(&web, "fix.sh", "echo fixed in $(basename \"$PWD\")");
    fs::create_dir(bench.near.join("work")).unwrap();
    program(&bench, ASH);
    say(&bench, None, &[("api", Path::new("/api")), ("web", &web)]);
    (bench, web)
}

fn command(bench: &Bench, args: &[&str]) -> Command {
    let mut command = bench.command(args);
    command.env_remove("ARC_SESSION");
    command.current_dir(bench.near.join("work"));
    command
}

fn arc(bench: &Bench, args: &[&str]) -> Output {
    finish(command(bench, args))
}

#[test]
fn a_name_stands_for_a_directory_here() {
    let (bench, web) = bench();
    arc(&bench, &["push", "@web", "box:web"])
        .ok()
        .says("/far/web: sent 2 files");
    assert_eq!(bench.text("web/src/a.rs"), "a");
    let path = web.to_str().unwrap();
    fs::write(web.join("src/a.rs"), "b").unwrap();
    arc(&bench, &["push", path, "box:web"])
        .ok()
        .says("sent 1 file");
    arc(&bench, &["push", "@web/src", "box:src"]).ok();
    arc(&bench, &["push", "@web/src/a.rs", "box:one/"]).ok();
    assert_eq!(bench.text("src/a.rs"), "b");
    assert_eq!(bench.text("one/a.rs"), "b");
    arc(&bench, &["push", "@web/gone", "box:gone"])
        .failed(125)
        .says(&format!("there is no {path}/gone here"));

    arc(&bench, &["pull", "box:src", "@web/got"]).ok();
    arc(&bench, &["pull", "box:src/a.rs", "@web/new/"]).ok();
    arc(&bench, &["pull", "box:src/a.rs", "@web/"]).ok();
    arc(&bench, &["pull", "box:src/a.rs", "@web/b.rs"]).ok();
    for name in ["got/a.rs", "new/a.rs", "a.rs", "b.rs"] {
        assert_eq!(fs::read(web.join(name)).unwrap(), b"b", "{name}");
    }

    let script = ["run", "-n", "box", "-C", "src", "--script", "@web/fix.sh"];
    arc(&bench, &script).ok().says("fixed in src");
    let exe = Path::new(env!("CARGO_BIN_EXE_arc"));
    say(&bench, None, &[("build", exe.parent().unwrap())]);
    let refresh = [
        "node",
        "refresh",
        "box",
        "--runner-binary",
        if cfg!(windows) {
            "@build/arc.exe"
        } else {
            "@build/arc"
        },
    ];
    arc(&bench, &refresh).ok();
    assert_eq!(fs::read_dir(bench.near.join("work")).unwrap().count(), 0);
}

#[test]
fn an_unknown_name_is_never_a_path() {
    let (bench, _) = bench();
    bench.put("out/a", "a");
    let work = bench.near.join("work");
    let refused = |args: &[&str]| {
        arc(&bench, args)
            .failed(125)
            .says("no directory has the name 'wbe' in session here of ash; there is @api, @web\n")
            .says("ash bind wbe DIR")
            .says(": ./@wbe")
    };
    let calls = [
        &["push", "@wbe", "box:web"][..],
        &["push", "@wbe/src", "box:web"],
        &["pull", "box:out", "@wbe"],
        &["pull", "box:out", "@wbe/out"],
        &["run", "-n", "box", "--script", "@wbe/x.sh"],
    ];
    for args in calls {
        refused(args);
    }
    let error = arc(&bench, &["push", "@wbe", "box:web", "--json"]).json();
    assert_eq!(error["error"]["code"], "not_found");
    assert!(!work.join("@wbe").exists());
    put(&work, "@wbe/src/x", "x");
    put(&work, "@wbe/x.sh", "true");
    for args in calls {
        refused(args);
    }
    assert!(!bench.far.join("web").exists());
    arc(&bench, &["push", "./@wbe", "box:web"]).ok();
    assert_eq!(bench.text("web/src/x"), "x");

    put(&work, "@web/src/x", "x");
    arc(&bench, &["push", "@web/src", "box:web"])
        .failed(125)
        .says("something called that here, too")
        .says(": ./@web/src");
    put(&work, "@Lib/x", "x");
    arc(&bench, &["push", "@Lib", "box:other"]).ok();
    arc(&bench, &["push", "@Lib", "box:./@web"]).ok();
    assert_eq!(bench.text("@web/x"), "x");
}

#[test]
fn a_name_that_does_not_work_says_why() {
    let (bench, web) = bench();
    let push = || arc(&bench, &["push", "@web", "box:web"]).failed(125);
    fs::rename(&web, bench.near.join("moved")).unwrap();
    push().says("project/web, which is gone");
    let expired = json!({ "cwd": null, "slots": { "web": "/old/web" }, "ttl_ms": 1 });
    let data = json!({ "session": "here", "slots": [], "expired": expired });
    answer(&bench, None, &json!({ "data": data, "error": null }));
    push()
        .says("session here of ash has expired, and with it the name 'web'")
        .says("ash bind web /old/web");
    say(&bench, None, &[]);
    push().says("; there is none\n");
    let error = json!({ "code": "session", "message": "it is damaged" });
    answer(&bench, None, &json!({ "data": null, "error": error }));
    push().says("ash cannot say which names there are: it is damaged");
    answer(&bench, None, &json!("later"));
    push().says("does not understand");
    program(
        &bench,
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 2\ntouch \"$HOME/ran\"\n",
    );
    push().says("there is no ash on the PATH");
    assert!(!bench.near.join("ran").exists());
}

#[test]
fn another_session_is_never_used_without_a_word() {
    let (bench, web) = bench();
    let other = bench.near.join("project/other");
    put(&other, "b.rs", "b");
    let push = |args: &[&str], variable: &str| {
        let args = [&["push", "@web", "box:web", "--force"], args].concat();
        let mut command = command(&bench, &args);
        command.env("ARC_SESSION", variable);
        finish(command)
    };
    push(&[], "here").ok();

    say(&bench, Some("mine"), &[("api", &other)]);
    push(&[], "mine")
        .failed(125)
        .says("no directory has the name 'web' in session mine, which ARC_SESSION names; there is @api\n")
        .says(&format!("ash uses session here here, where it is {}", web.display()))
        .says("--session here\n")
        .says(&format!(
            "ash bind web {} {}",
            common::quoted(web.to_str().unwrap()),
            common::quoted("--session=mine")
        ));
    push(&["--session", "mine"], "here")
        .failed(125)
        .says("which --session names");
    push(&["--session", "here"], "mine").ok();

    say(&bench, Some("mine"), &[("web", &other)]);
    push(&[], "mine")
        .failed(125)
        .says(&format!("'@web' is {} in session mine", other.display()))
        .says(&format!("{} in session here", web.display()))
        .says("--session mine or --session here");
    assert!(!bench.far.join("web/b.rs").exists());
    push(&["--session", "mine"], "here").ok().says(&format!(
        "[arc] @web is {} in session mine;",
        other.display()
    ));
    assert_eq!(bench.text("web/b.rs"), "b");

    say(&bench, Some("mine"), &[("web", &web)]);
    push(&[], "mine").ok().never_says("session");
    say(&bench, None, &[("api", &other)]);
    push(&[], "mine").ok();
    say(&bench, Some("mine"), &[]);
    push(&[], "mine")
        .failed(125)
        .says("in session mine of ash; there is none")
        .says("session here here, which does not have it either; there is @api");
}

fn places(bench: &Bench) -> Vec<String> {
    let entries = fs::read_dir(bench.far.join("arc")).into_iter().flatten();
    let names = entries.map(|entry| entry.unwrap().file_name());
    let mut names: Vec<String> = names.map(|name| name.into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn each_directory_has_one_of_its_own_on_a_node() {
    let (bench, web) = bench();
    let other = bench.near.join("other/web");
    put(&other, "src/a.rs", "other");
    let run = ["run", "-n", "box", "-C", "@web", "--", "cat", "src/a.rs"];
    arc(&bench, &run)
        .failed(125)
        .says("no such directory: arc/web-")
        .says("there: arc push @web box:@web\n");
    arc(&bench, &["push", "@web", "box:@web"])
        .ok()
        .says("/far/arc/web-");
    assert!(arc(&bench, &run).ok().out.ends_with("\na\n"));
    say(&bench, None, &[("web", &other)]);
    arc(&bench, &["push", "@web", "box:@web"]).ok();
    assert!(arc(&bench, &run).ok().out.ends_with("\nother\n"));
    let names = places(&bench);
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().all(|name| name.starts_with("web-")));

    put(&web, "src/a.rs", "newer");
    say(&bench, None, &[("api", &web), ("web", &other)]);
    arc(
        &bench,
        &["run", "-n", "box", "-C", "@api/src", "--", "true"],
    )
    .ok()
    .says(&format!("to send it: arc push {} ", common::quoted("@api")))
    .says(&format!("/far/arc/{}", {
        let is_it = |name: &&String| bench.text(&format!("arc/{name}/src/a.rs")) == "a";
        names.iter().find(is_it).unwrap()
    }));
    arc(&bench, &["push", "@api", "box:@api"]).ok();
    arc(&bench, &["push", "@api/src", "box:@api/deep/src"]).ok();
    assert_eq!(places(&bench), names);
    put(&web, "src/a.rs", "newest");
    arc(&bench, &["run", "-n", "box", "-C", "@api", "--", "true"])
        .ok()
        .says(&format!(
            "to send it: arc push {} {}\n",
            common::quoted("@api"),
            common::quoted("box:@api")
        ));
    arc(&bench, &["pull", "box:@api/src/a.rs", "got"]).ok();
    let got = fs::read(bench.near.join("work/got")).unwrap();
    assert_eq!(got, b"newer");

    arc(&bench, &["push", "@api/src/a.rs", "box:@api/.env/"]).ok();
    put(&web, "vars", "TOKEN=secret-of-web\n");
    arc(&bench, &["push", "@api/vars", "box:@api/vars"]).ok();
    let env = ["run", "-n", "box", "--env-file", "@api/vars", "--shell"];
    arc(
        &bench,
        &[&env[..], &["test $TOKEN = secret-of-web"]].concat(),
    )
    .ok();
}

#[test]
fn the_workspace_around_has_one_without_a_name() {
    let (bench, web) = bench();
    put(&web, ".jj/x", "");
    let at = |dir: &Path, args: &[&str]| {
        let mut command = command(&bench, args);
        command.current_dir(dir);
        finish(command)
    };
    let src = web.join("src");
    let run = ["run", "-n", "box", "-C", "@", "--", "cat", "src/a.rs"];
    at(&src, &run).failed(125).says(&format!(
        "there: arc push {} box:@\n",
        common::quoted(web.to_str().unwrap())
    ));
    at(&web, &["push", ".", "box:@"]).ok();
    at(&src, &run).ok();
    at(
        &web,
        &["run", "-n", "box", "-C", "@/src", "--", "cat", "a.rs"],
    )
    .ok();
    arc(&bench, &["push", "@web", "box:@web"]).ok();
    assert_eq!(places(&bench).len(), 1);
    arc(&bench, &run).failed(125).says("arc/work-");
    put(&web, "src/a.rs", "newer");
    at(&web, &run).ok().says("to send it: arc push . ");
}

#[test]
fn a_real_directory_with_such_a_name_is_not_taken_for_it() {
    let (bench, web) = bench();
    bench.put("@web/src/a.rs", "real");
    bench.put("@web/vars", "A=1\n");
    let calls = [
        &["push", "@web", "box:@web"][..],
        &["push", "@web", "box:@web/sub", "--dry-run"],
        &["pull", "box:@web/src", "@web/got"],
        &["run", "-n", "box", "-C", "@web", "--", "true"],
        &["run", "-n", "box", "--env-file", "@web/vars", "--", "true"],
        &["start", "box:x", "-C", "@web/src", "--", "true"],
    ];
    for args in calls {
        arc(&bench, args)
            .failed(125)
            .says("'@web' stands for a directory that arc picks, and there is something called")
            .says("\nfor the latter: ./@web\n");
    }
    assert_eq!(places(&bench), [] as [&str; 0]);
    let run = ["run", "-n", "box", "-C", "./@web/src", "--", "cat", "a.rs"];
    arc(&bench, &run).ok().says("real");
    put(&web, "b.rs", "b");
    arc(&bench, &["push", "@web/b.rs", "box:./@web/b.rs"]).ok();
    assert_eq!(bench.text("@web/b.rs"), "b");
    let run = ["run", "-n", "box", "-C", "@wbe", "--", "true"];
    arc(&bench, &run)
        .failed(125)
        .says("no directory has the name 'wbe'")
        .says("ash bind wbe DIR")
        .says(": ./@wbe\n");
}

#[test]
fn names_come_from_the_real_ash() {
    let Some(program) = env::var_os("ARC_TEST_ASH") else {
        println!("ARC_TEST_ASH is not set");
        return;
    };
    let bench = Bench::new();
    let place = bench
        .near
        .join(format!("bin/ash{}", env::consts::EXE_SUFFIX));
    common::link(Path::new(&program), &place);
    let web = bench.near.join("web files");
    put(&web, "a.rs", "a");
    let states = bench.root.join("tmp");
    fs::create_dir(&states).unwrap();
    for sign in [".git", ".jj"] {
        let top = bench.near.join(format!("top{sign}"));
        put(&top, &format!("{sign}/x"), "");
        fs::create_dir(top.join("deep")).unwrap();
        let call = |dir: &str, program: &str, args: &[&str]| {
            let model = bench.command::<&str>(&[]);
            let mut command = Command::new(program);
            command.args(args).current_dir(top.join(dir));
            for (name, value) in model.get_envs() {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            command
                .env_remove("ARC_SESSION")
                .env("TMPDIR", &states)
                .env("TMP", &states);
            finish(command)
        };
        let ash = |dir: &str, args: &[&str]| call(dir, place.to_str().unwrap(), args);
        let arc = |dir: &str, args: &[&str]| call(dir, bench.program().to_str().unwrap(), args);
        let to = format!("box:to{sign}");
        ash("", &["bind", "web", "../web files"]).ok();
        arc("deep", &["push", "@web", &to]).ok();
        assert_eq!(bench.text(&format!("to{sign}/a.rs")), "a");
        arc("deep", &["push", "@wbe", &to])
            .failed(125)
            .says("; there is @web\n");
        let other = ["push", "@web", &to, "--session", "other"];
        let refused = arc("deep", &other)
            .failed(125)
            .says("which --session names");
        let bind = refused
            .error
            .lines()
            .find_map(|line| line.split_once(", too: "));
        call("", "sh", &["-c", bind.unwrap().1]).ok();
        arc("deep", &other).ok();
        for args in [&["end"][..], &["end", "--session", "other"]] {
            ash("deep", args).ok();
        }
        arc("deep", &["push", "@web", &to])
            .failed(125)
            .says("; there is none\n");
    }
}
