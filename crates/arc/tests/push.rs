mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime};

use common::{Bench, Output, executable, finish, is_executable, put, symlink, until};

fn git(dir: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["-c", "protocol.file.allow=always"]);
    git.args([
        "-c",
        "user.name=x",
        "-c",
        "user.email=x@example.com",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.symlinks=true",
    ]);
    finish({
        git.args(args);
        git
    })
    .ok();
}

fn repository(bench: &Bench) -> PathBuf {
    let api = bench.near.join("api");
    fs::create_dir(&api).unwrap();
    git(&api, &["init", "-q"]);
    put(&api, ".gitignore", "/target\n*.env\n");
    put(&api, "src/main.rs", "fn main() {}\n");
    put(&api, "tests/a.rs", "// a\n");
    put(&api, "run.sh", "#!/bin/sh\n");
    executable(&api.join("run.sh"));
    symlink("src/main.rs", api.join("link")).unwrap();
    git(&api, &["add", "."]);
    put(&api, "new.txt", "not added yet\n");
    put(&api, "secret.env", "A=1\n");
    put(&api, "target/big", vec![7; 1 << 20]);
    api
}

fn push(bench: &Bench, rest: &[&str]) -> Output {
    bench.arc(&[&["push", "api", "box:api"], rest].concat())
}

fn files(root: &Path) -> Vec<(String, String)> {
    let paths = arc::tree::list_all(root).unwrap();
    let text = |path: &PathBuf| {
        let whole = root.join(path);
        match fs::read_link(&whole) {
            Ok(target) => format!("-> {}", common::slashes(target.to_str().unwrap())),
            Err(_) => String::from_utf8_lossy(&fs::read(whole).unwrap()).into_owned(),
        }
    };
    let named = |path: PathBuf| (common::slashes(&path.to_string_lossy()), text(&path));
    paths.into_iter().map(named).collect()
}

fn names(root: &Path) -> Vec<String> {
    files(root).into_iter().map(|(name, _)| name).collect()
}

#[test]
fn what_git_would_keep_is_pushed() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &["--dry-run"])
        .ok()
        .says("would send 6 files")
        .says("+ src/main.rs");
    let far = bench.far.join("api");
    assert!(!far.exists());
    push(&bench, &[]).ok().says("/far/api: sent 6 files (");
    let expected = [
        ".gitignore",
        "link",
        "new.txt",
        "run.sh",
        "src/main.rs",
        "tests/a.rs",
    ];
    assert_eq!(names(&far), expected);
    assert_eq!(
        fs::read_link(far.join("link")).unwrap(),
        Path::new("src/main.rs")
    );
    assert!(is_executable(&far.join("run.sh")));
    assert!(cfg!(windows) || !is_executable(&far.join("new.txt")));

    let stamp = || {
        let path = far.join("src/main.rs");
        arc::tree::Stamp::of(&path, &path.metadata().unwrap())
    };
    let before = stamp();
    push(&bench, &[])
        .ok()
        .says("sent 0 files (0 B), 6 unchanged, 0 B on the way");
    assert_eq!(stamp(), before);

    if cfg!(unix) {
        executable(&api.join("new.txt"));
        push(&bench, &[]).ok().says("changed the mode of 1");
        assert!(is_executable(&far.join("new.txt")));
    }
}

#[test]
fn patterns_add_files_and_leave_them_out() {
    let bench = Bench::new();
    repository(&bench);
    push(
        &bench,
        &[
            "--include",
            "*.env",
            "--include",
            "target/big",
            "--exclude",
            "tests/",
        ],
    )
    .ok();
    let far = names(&bench.far.join("api"));
    assert!(far.contains(&"secret.env".to_owned()) && far.contains(&"target/big".to_owned()));
    assert!(!far.contains(&"tests/a.rs".to_owned()));
    push(&bench, &["--exclude", "src"])
        .ok()
        .never_says("deleted");
    assert!(bench.far.join("api/src/main.rs").exists());
    assert!(bench.far.join("api/secret.env").exists());
}

#[test]
fn a_directory_without_git_has_rules_too() {
    let bench = Bench::new();
    let api = bench.near.join("api");
    for name in [
        ".gitignore",
        "a.txt",
        ".hidden",
        "node_modules/x",
        "target/y",
        "sub/target/z",
        "x.log",
    ] {
        put(&api, name, "*.log\n");
    }
    push(&bench, &[]).ok();
    assert_eq!(
        names(&bench.far.join("api")),
        [".gitignore", ".hidden", "a.txt"]
    );
}

#[test]
fn what_is_gone_here_goes_there() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    let far = bench.far.join("api");
    put(&far, "target/debug/app", "built");
    put(&far, "by-hand", "mine");
    fs::remove_file(api.join("tests/a.rs")).unwrap();
    fs::remove_file(api.join("src/main.rs")).unwrap();
    put(&api, "src/lib.rs", "");
    push(&bench, &["--dry-run"])
        .ok()
        .says("would delete 2")
        .says("- tests/a.rs");
    assert!(far.join("tests/a.rs").exists());
    push(&bench, &[]).ok().says("deleted 2");
    assert!(!far.join("tests").exists(), "an empty folder stays");
    assert!(far.join("src/lib.rs").exists());
    assert!(!far.join("src/main.rs").exists());
    assert_eq!(fs::read(far.join("target/debug/app")).unwrap(), b"built");
    assert_eq!(fs::read(far.join("by-hand")).unwrap(), b"mine");
}

#[test]
fn a_change_on_the_node_is_not_lost() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    let far = bench.far.join("api");
    put(&far, "src/main.rs", "changed there");
    put(&far, "by-hand", "theirs");
    fs::remove_file(api.join("tests/a.rs")).unwrap();
    put(&far, "tests/a.rs", "changed there too");
    put(&api, "src/main.rs", "changed here");
    put(&api, "by-hand", "ours");
    put(&api, "other", "new");
    let before = files(&far);
    push(&bench, &[])
        .failed(125)
        .says("nothing was written")
        .says("\n  src/main.rs")
        .says("\n  tests/a.rs")
        .says("\n  by-hand")
        .never_says("other")
        .says("--force");
    assert_eq!(files(&far), before);
    push(&bench, &["--force"]).ok();
    assert_eq!(fs::read(far.join("src/main.rs")).unwrap(), b"changed here");
    assert_eq!(fs::read(far.join("by-hand")).unwrap(), b"ours");
    assert!(!far.join("tests/a.rs").exists());

    put(&api, "src/main.rs", "same");
    put(&far, "src/main.rs", "same");
    push(&bench, &[]).ok().says("sent 0 files");
    put(&api, "src/main.rs", "again");
    push(&bench, &[]).ok().says("sent 1 file ");
}

#[test]
fn another_place_deletes_nothing_by_itself() {
    let bench = Bench::new();
    repository(&bench);
    push(&bench, &[]).ok();
    put(&bench.near, "web/index.html", "");
    let web = ["push", "web", "box:api"];
    bench
        .arc(&web)
        .failed(125)
        .says("the last push into")
        .says("src/main.rs")
        .says("--force");
    assert!(!bench.far.join("api/index.html").exists());
    bench
        .arc(&[&web[..], &["--force"]].concat())
        .ok()
        .says("deleted 6");
    assert_eq!(names(&bench.far.join("api")), ["index.html"]);
}

#[test]
fn files_and_folders_change_places() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    fs::remove_dir_all(api.join("src")).unwrap();
    put(&api, "src", "a file now");
    fs::remove_file(api.join("new.txt")).unwrap();
    put(&api, "new.txt/a/b", "a folder now");
    fs::remove_file(api.join("link")).unwrap();
    symlink("src", api.join("link")).unwrap();
    push(&bench, &[]).ok();
    let far = bench.far.join("api");
    assert_eq!(fs::read(far.join("src")).unwrap(), b"a file now");
    assert_eq!(fs::read(far.join("new.txt/a/b")).unwrap(), b"a folder now");
    assert_eq!(fs::read_link(far.join("link")).unwrap(), Path::new("src"));

    put(&far, "new.txt/other", "x");
    fs::remove_dir_all(api.join("new.txt")).unwrap();
    put(&api, "new.txt", "a file again");
    push(&bench, &["--force"])
        .failed(125)
        .says("which arc never deletes");
    assert!(far.join("new.txt/a/b").exists());
}

#[test]
fn links_lead_nowhere_else() {
    let bench = Bench::new();
    let api = repository(&bench);
    symlink("../../outside", api.join("out")).unwrap();
    symlink("/etc/passwd", api.join("src/passwd")).unwrap();
    push(&bench, &[])
        .failed(125)
        .says("\n  out")
        .says("\n  src/passwd")
        .says("--exclude");
    push(&bench, &["--exclude", "out", "--exclude", "passwd"]).ok();
    let far = bench.far.join("api");
    fs::remove_dir_all(far.join("tests")).unwrap();
    fs::create_dir(bench.far.join("elsewhere")).unwrap();
    symlink(bench.far.join("elsewhere"), far.join("tests")).unwrap();
    push(
        &bench,
        &["--force", "--exclude", "out", "--exclude", "passwd"],
    )
    .failed(125)
    .says("leads out of the directory");
    assert!(names(&bench.far.join("elsewhere")).is_empty());
}

#[test]
fn a_submodule_comes_along() {
    let bench = Bench::new();
    let inner = bench.near.join("inner");
    fs::create_dir(&inner).unwrap();
    git(&inner, &["init", "-q"]);
    put(&inner, "lib.rs", "// inner\n");
    put(&inner, ".gitignore", "built\n");
    git(&inner, &["add", "."]);
    git(&inner, &["commit", "-qm", "x"]);
    let api = repository(&bench);
    git(
        &api,
        &["submodule", "--quiet", "add", "../inner", "vendor/inner"],
    );
    put(&api, "vendor/inner/built", "no");
    put(&api, "vendor/inner/new", "yes");
    push(&bench, &[]).ok();
    let far = bench.far.join("api/vendor/inner");
    assert_eq!(names(&far), [".gitignore", "lib.rs", "new"]);
    git(
        &api,
        &["submodule", "--quiet", "deinit", "-f", "vendor/inner"],
    );
    push(&bench, &[])
        .ok()
        .says("submodule vendor/inner is not checked out");
}

#[test]
fn a_connection_that_breaks_leaves_no_half_files() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    let mut big = vec![0; 60 << 20];
    let mut state = 1_u64;
    for byte in &mut big {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        *byte = (state >> 56) as u8;
    }
    put(&api, "big", &big);
    put(&api, "src/main.rs", "new");
    let mut command = bench.command(&["push", "api", "box:api"]);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let before = bench.gate.sent();
    let child = command.spawn().unwrap();
    until("much is sent", || bench.gate.sent() > before + (5 << 20));
    bench.gate.cut();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let far = bench.far.join("api");
    assert_eq!(
        fs::read(far.join("src/main.rs")).unwrap(),
        b"fn main() {}\n"
    );
    let is_clean = || {
        let mut entries = fs::read_dir(&far).unwrap().flatten();
        !entries.any(|entry| entry.file_name().to_string_lossy().starts_with(".arc"))
    };
    if cfg!(unix) {
        until("the folder of the push is gone", is_clean);
    }
    push(&bench, &[]).ok().says("sent 2 files");
    assert!(is_clean());
    assert_eq!(fs::read(far.join("big")).unwrap(), big);
}

#[test]
fn a_single_file_goes_where_it_belongs() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    let one = |from: &str, to: &str| bench.arc(&["push", from, to]);
    put(&api, "src/main.rs", "newer");
    one("api/src/main.rs", "box:api/src")
        .ok()
        .says("sent 1 file ");
    push(&bench, &[]).ok().says("sent 0 files");
    put(&api, "src/main.rs", "newest");
    one("api/src/main.rs", "box:api/src/main.rs").ok();
    push(&bench, &[])
        .ok()
        .says("sent 0 files")
        .never_says("deleted");
    assert_eq!(
        fs::read(bench.far.join("api/src/main.rs")).unwrap(),
        b"newest"
    );
    one("api/secret.env", "box:conf/app.env").ok();
    assert_eq!(bench.text("conf/app.env"), "A=1\n");
    one("api/secret.env", "box:new/").ok();
    assert_eq!(bench.text("new/secret.env"), "A=1\n");
    bench.put("conf/app.env", "theirs");
    one("api/secret.env", "box:conf/app.env")
        .failed(125)
        .says("app.env")
        .says("--force");
    one("api/gone", "box:x")
        .failed(125)
        .says("there is no api/gone here");
}

#[test]
fn an_empty_push_is_refused() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    bench
        .arc(&["push", "api/target", "box:api"])
        .failed(125)
        .says("nothing to push");
    fs::remove_dir_all(&api).unwrap();
    fs::create_dir(&api).unwrap();
    push(&bench, &[]).failed(125);
    assert!(bench.far.join("api/src/main.rs").exists());
}

#[test]
fn a_job_in_the_directory_is_named() {
    let bench = Bench::new();
    let api = repository(&bench);
    push(&bench, &[]).ok();
    bench
        .arc(&["start", "box:srv", "-C", "api/src", "--", "sleep", "600"])
        .ok();
    put(&api, "src/main.rs", "new");
    push(&bench, &[])
        .ok()
        .says("a job runs in this directory: srv #1");
    bench.arc(&["stop", "box:srv"]).ok();
}

#[test]
fn a_build_sees_what_was_pushed() {
    let bench = Bench::new();
    let api = bench.near.join("api");
    put(
        &api,
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    put(&api, "src/main.rs", "fn main() { println!(\"one\"); }\n");
    push(&bench, &[]).ok();
    if cfg!(unix) {
        find_cargo(&bench);
    }
    let build = ["run", "-n", "box", "-C", "api", "--", "cargo", "run", "-q"];
    bench.arc(&build).ok().says("one");
    put(&api, "src/main.rs", "fn main() { println!(\"two\"); }\n");
    let old = SystemTime::now() - Duration::from_secs(3600);
    let main = fs::File::options()
        .write(true)
        .open(api.join("src/main.rs"));
    main.unwrap().set_modified(old).unwrap();
    push(&bench, &[]).ok().says("sent 1 file ");
    bench.arc(&build).ok().says("two");
    thread::yield_now();
}

fn find_cargo(bench: &Bench) {
    let cargo = common::find("cargo");
    let home = std::env::var("CARGO_HOME").or_else(|_| {
        let home = std::env::var("HOME");
        home.map(|home| format!("{home}/.cargo"))
    });
    let rustup = std::env::var("RUSTUP_HOME").or_else(|_| {
        let home = std::env::var("HOME");
        home.map(|home| format!("{home}/.rustup"))
    });
    let profile = format!(
        "export PATH={}:$PATH CARGO_HOME={} RUSTUP_HOME={}\n",
        cargo.parent().unwrap().display(),
        home.unwrap(),
        rustup.unwrap()
    );
    bench.put(".bash_profile", &profile);
    bench.put(".zprofile", &profile);
}

#[test]
fn a_list_of_a_newer_version_is_left_alone() {
    let bench = Bench::new();
    common::put(&bench.near, "p/a", "1");
    let push = ["push", "p", "box:p", "--json"];
    bench.arc(&push).ok();
    let lists = fs::read_dir(bench.far.join(".local/state/arc/written")).unwrap();
    let mut lists = lists.map(|entry| entry.unwrap().path());
    let list = lists.find(|path| path.extension().is_some_and(|it| it == "json"));
    let list = list.unwrap();
    let newer = fs::read_to_string(&list)
        .unwrap()
        .replace("\"schema\":1", "\"schema\":99");
    fs::write(&list, &newer).unwrap();
    common::put(&bench.near, "p/a", "2");
    let refused = bench.arc(&push).failed(125).json();
    assert_eq!(refused["error"]["code"], "state", "{refused}");
    assert_eq!(bench.text("p/a"), "1");
    assert_eq!(fs::read_to_string(&list).unwrap(), newer);
}

fn one(bench: &Bench, from: &str, to: &str, rest: &[&str]) -> Output {
    bench.arc(&[&["push", from, to], rest].concat())
}

fn run_cat(bench: &Bench, dir: &str, file: &str) -> Output {
    bench
        .arc(&["run", "-n", "box", "-C", dir, "--", "cat", file])
        .ok()
}

#[test]
fn a_worktree_does_not_take_the_place_of_another() {
    let bench = Bench::new();
    let api = repository(&bench);
    git(&api, &["commit", "-qm", "x"]);
    git(&api, &["worktree", "add", "-q", "../fix"]);
    let fix = bench.near.join("fix");
    put(&api, "src/main.rs", "of api");
    put(&fix, "src/main.rs", "of fix");
    push(&bench, &[]).ok();
    let far = bench.far.join("api");
    let before = files(&far);

    fs::copy(api.join("new.txt"), fix.join("new.txt")).unwrap();
    for rest in [&[][..], &["--dry-run"]] {
        one(&bench, "fix", "box:api", rest)
            .failed(125)
            .says("nothing was written: the last push into")
            .says(&format!("came from {} on ", api.display()))
            .says("\n  src/main.rs\n")
            .never_says("run.sh")
            .says("such as box:api-2")
            .says("--force");
    }
    let refused = one(&bench, "fix", "box:api", &["--json"]).failed(125);
    assert_eq!(refused.json()["error"]["code"], "conflict");
    assert_eq!(files(&far), before);
    run_cat(&bench, "api", "src/main.rs").says("of api");

    one(&bench, "fix", "box:api-2", &[]).ok();
    run_cat(&bench, "api-2", "src/main.rs").says("of fix");
    put(&api, "src/main.rs", "of api again");
    push(&bench, &[]).ok().says("sent 1 file ");

    one(&bench, "fix", "box:api", &["--force"]).ok();
    one(&bench, "fix", "box:api", &[]).ok().says("sent 0 files");
    push(&bench, &[])
        .failed(125)
        .says(&format!("came from {} on ", fix.display()));
    run_cat(&bench, "api", "src/main.rs").says("of fix");
    push(&bench, &["--force"]).ok();
    run_cat(&bench, "api", "src/main.rs").says("of api again");
}

#[test]
fn the_same_files_from_elsewhere_claim_nothing() {
    let bench = Bench::new();
    for name in ["a", "b"] {
        put(&bench.near, &format!("{name}/x"), "1");
    }
    one(&bench, "a", "box:api", &[]).ok();
    one(&bench, "b", "box:api", &[])
        .ok()
        .says("sent 0 files")
        .says("the files there are the same, but came from");
    put(&bench.near, "a/x", "2");
    one(&bench, "a", "box:api", &[]).ok().says("sent 1 file ");
    one(&bench, "b", "box:api", &[]).failed(125).says("\n  x\n");
    put(&bench.near, "b/x", "2");
    put(&bench.near, "b/more", "");
    one(&bench, "b", "box:api", &[])
        .failed(125)
        .says("\n  more\n");
    assert_eq!(names(&bench.far.join("api")), ["x"]);
    bench.put("api/x", "by hand");
    one(&bench, "b", "box:api", &[])
        .failed(125)
        .says("came from")
        .says("changed on the node as well");
}

#[test]
fn a_place_belongs_to_a_path_on_a_machine() {
    let bench = Bench::new();
    put(&bench.near, "a/x", "1");
    one(&bench, "a", "box:api", &[]).ok();
    let client = bench.near.join(".local/state/arc/client.json");
    let own = fs::read_to_string(&client).unwrap();
    fs::write(&client, "\"0123456789abcdef0123456789abcdef\"").unwrap();
    put(&bench.near, "a/x", "2");
    one(&bench, "a", "box:api", &[])
        .failed(125)
        .says("came from");
    fs::write(&client, own).unwrap();
    one(&bench, "a", "box:api", &[]).ok();
    fs::rename(bench.near.join("a"), bench.near.join("b")).unwrap();
    one(&bench, "b", "box:api", &[]).ok();
    put(&bench.near, "b/x", "3");
    one(&bench, "b", "box:api", &[]).failed(125);
    one(&bench, "b", "box:api", &["--force"]).ok();
    put(&bench.near, "b/x", "4");
    one(&bench, "b", "box:api", &[]).ok();
}

#[test]
fn a_single_file_takes_no_place_of_another() {
    let bench = Bench::new();
    let api = repository(&bench);
    git(&api, &["commit", "-qm", "x"]);
    git(&api, &["worktree", "add", "-q", "target/fix"]);
    let fix = api.join("target/fix");
    push(&bench, &[]).ok();
    put(&fix, "src/main.rs", "of fix");
    let main = ["api/target/fix/src/main.rs", "box:api/src/main.rs"];
    one(&bench, main[0], main[1], &[])
        .failed(125)
        .says("\n  src/main.rs\n");
    put(&api, "src/other.rs", "other");
    one(&bench, "api/src/other.rs", main[1], &[]).ok();
    push(&bench, &[]).ok();
    one(&bench, main[0], main[1], &["--force"]).ok();
    push(&bench, &[])
        .failed(125)
        .says(&format!("came from {}", fix.join("src/main.rs").display()));
    push(&bench, &["--force"]).ok();
    push(&bench, &[]).ok().says("sent 0 files");

    put(&bench.near, "settings", "1");
    let settings = |rest: &[&str]| one(&bench, "settings", "box:api/conf", rest);
    settings(&[]).ok();
    push(&bench, &[]).ok().never_says("deleted");
    put(&bench.near, "settings", "2");
    settings(&[]).ok();
    assert_eq!(bench.text("api/conf"), "2");
    put(&api, "conf", "of api");
    push(&bench, &[]).failed(125).says("\n  conf\n");
    one(&bench, "api/new.txt", "box:etc/conf", &[]).ok();
    one(&bench, "settings", "box:etc/conf", &[])
        .failed(125)
        .says("new.txt on ");
}

#[test]
fn a_place_inside_another_one_is_safe_too() {
    let bench = Bench::new();
    put(&bench.near, "a/sub/x", "of a");
    put(&bench.near, "b/x", "of b");
    one(&bench, "a", "box:api", &[]).ok();
    one(&bench, "b", "box:api/sub", &[]).failed(125);
    one(&bench, "b", "box:api/sub", &["--force"]).ok();
    put(&bench.near, "a/sub/x", "of a again");
    one(&bench, "a", "box:api", &[]).failed(125).says("sub/x");
    one(&bench, "b", "box:web/sub", &[]).ok();
    one(&bench, "a", "box:web", &[]).failed(125).says("sub/x");
    assert_eq!(bench.text("web/sub/x"), "of b");
}

#[test]
fn only_one_of_two_pushes_at_once_wins() {
    let bench = Bench::new();
    for name in ["a", "b"] {
        put(&bench.near, &format!("{name}/x"), name);
    }
    let start = |name: &str| {
        let mut command = bench.command(&["push", name, "box:api"]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command.spawn().unwrap()
    };
    let children = ["a", "b"].map(start);
    let exits = children.map(|mut child| child.wait().unwrap().code());
    let winner = match exits {
        [Some(0), Some(125)] => "a",
        [Some(125), Some(0)] => "b",
        _ => panic!("{exits:?}"),
    };
    assert_eq!(bench.text("api/x"), winner);
    let loser = if winner == "a" { "b" } else { "a" };
    one(&bench, loser, "box:api", &[])
        .failed(125)
        .says("came from");
}

#[test]
fn an_older_list_protects_what_it_knows() {
    let bench = Bench::new();
    let api = repository(&bench);
    put(&bench.near, "web/src/main.rs", "of web");
    push(&bench, &[]).ok();
    let edit = |change: &dyn Fn(&mut serde_json::Value)| {
        let lists = fs::read_dir(bench.far.join(".local/state/arc/written")).unwrap();
        let mut lists = lists.map(|entry| entry.unwrap().path());
        let list = lists.find(|path| path.extension().is_some_and(|it| it == "json"));
        let list = list.unwrap();
        let mut value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
        change(&mut value);
        fs::write(&list, value.to_string()).unwrap();
    };
    edit(&|list| {
        let source = list["source"].as_object_mut().unwrap();
        assert!(source.remove("top").is_some());
    });
    one(&bench, "web/src/main.rs", "box:api/src/main.rs", &[]).failed(125);
    one(&bench, "web", "box:api", &[]).failed(125);
    put(&api, "src/main.rs", "newer");
    one(&bench, "api/src/main.rs", "box:api/src/main.rs", &[]).ok();
    push(&bench, &[]).ok();

    edit(&|list| list["source"] = serde_json::Value::Null);
    one(&bench, "web/src/main.rs", "box:api/src/main.rs", &[]).ok();
    assert_eq!(bench.text("api/src/main.rs"), "of web");
}

fn jujutsu(dir: &Path, repository: Option<&str>) {
    match repository {
        Some(repository) => drop(put(dir, ".jj/repo", repository)),
        None => {
            put(dir, ".jj/repo/store/type", "git");
            put(dir, ".jj/repo/store/git/HEAD", "ref: refs/heads/main\n");
            put(dir, ".jj/repo/op_heads/heads/0a1b", "");
        }
    }
    put(dir, ".jj/working_copy/type", "local");
    put(dir, ".jj/working_copy/checkout", "1");
}

#[test]
fn a_jj_workspace_is_a_repository() {
    let bench = Bench::new();
    let api = bench.near.join("api");
    jujutsu(&api, None);
    put(&api, ".gitignore", "/target\n*.env\n");
    put(&api, "src/main.rs", "fn main() {}\n");
    put(&api, "src/target/mod.rs", "// not built\n");
    put(&api, "target/big", "built");
    put(&api, "secret.env", "A=1\n");
    put(
        &bench.near,
        ".gitconfig",
        "[core]\n\texcludesFile = ~/mine\n",
    );
    put(&bench.near, "mine", "*.swp\n");
    put(&api, "src/main.rs.swp", "");
    push(&bench, &[]).ok().says("sent 3 files ");
    let far = bench.far.join("api");
    let expected = [".gitignore", "src/main.rs", "src/target/mod.rs"];
    assert_eq!(names(&far), expected);

    put(&api, ".jj/working_copy/checkout", "2");
    push(&bench, &[]).ok().says("sent 0 files");
    push(&bench, &["--include", ".jj", "--include", "*.env"]).ok();
    push(&bench, &["--include", "*"]).ok();
    assert!(far.join("secret.env").exists() && far.join("target/big").exists());
    assert!(!far.join(".jj").exists());
}

#[test]
fn a_part_of_a_jj_workspace_follows_its_top() {
    let bench = Bench::new();
    let api = bench.near.join("api");
    jujutsu(&api, None);
    put(&bench.near, ".gitignore", "*.rs\n");
    put(&api, ".gitignore", "*.env\n/lib/out\n");
    for name in ["a.rs", "b.env", "out/c", "sub/d.env"] {
        put(&api, &format!("lib/{name}"), name);
    }
    one(&bench, "api/lib", "box:lib", &[]).ok();
    assert_eq!(names(&bench.far.join("lib")), ["a.rs"]);
}

#[test]
fn a_jj_workspace_inside_a_repository_is_one_of_its_own() {
    let bench = Bench::new();
    let api = repository(&bench);
    jujutsu(&api, None);
    let fix = api.join("target/fix");
    jujutsu(&fix, Some("../../../.jj/repo"));
    put(&fix, ".gitignore", "/target\n*.env\n");
    put(&fix, "src/main.rs", "of fix");
    put(&fix, "secret.env", "A=1\n");
    push(&bench, &[]).ok();
    one(&bench, "api/target/fix", "box:fix", &[]).ok();
    assert_eq!(names(&bench.far.join("fix")), [".gitignore", "src/main.rs"]);

    let main = ["api/target/fix/src/main.rs", "box:api/src/main.rs"];
    one(&bench, main[0], main[1], &[])
        .failed(125)
        .says("\n  src/main.rs\n");
    run_cat(&bench, "api", "src/main.rs").says("fn main() {}");
    put(&fix, "lib/other.rs", "other");
    one(
        &bench,
        "api/target/fix/lib/other.rs",
        "box:fix/src/main.rs",
        &[],
    )
    .ok();
    assert_eq!(bench.text("fix/src/main.rs"), "other");
}

#[test]
fn git_tells_what_to_push_beside_jj() {
    let bench = Bench::new();
    let api = repository(&bench);
    jujutsu(&api, None);
    git(&api, &["add", "-f", "secret.env"]);
    push(&bench, &[]).ok();
    let expected = [
        ".gitignore",
        "link",
        "new.txt",
        "run.sh",
        "secret.env",
        "src/main.rs",
        "tests/a.rs",
    ];
    assert_eq!(names(&bench.far.join("api")), expected);
    let all = bench.near.join("all");
    jujutsu(&all.join("a"), None);
    put(&all, "a/x", "1");
    put(&all, "b/target/x", "1");
    one(&bench, "all", "box:all", &[]).ok();
    assert_eq!(names(&bench.far.join("all")), ["a/x"]);
}
