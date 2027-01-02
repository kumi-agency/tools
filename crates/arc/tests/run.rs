mod common;

use common::{Bench, Setup, find};
use serde_json::json;

fn run(bench: &Bench, rest: &[&str]) -> common::Output {
    bench.arc(&[&["run", "-n", "box"], rest].concat())
}

#[test]
fn the_result_is_that_of_the_command() {
    let bench = Bench::new();
    let far = bench.far.display();
    let output = run(&bench, &["--", "echo", "hi"]).ok();
    let head = format!("[box] #1 {far} exit=0 (");
    assert!(output.out.starts_with(&head), "{output:?}");
    assert!(output.out.ends_with("\nhi\n"), "{output:?}");
    assert_eq!(output.error, "");
    run(&bench, &["--", "sh", "-c", "exit 7"])
        .failed(7)
        .says("#2")
        .says("exit=7");
    run(&bench, &["echo a && false"]).failed(1).says("\na\n");
    #[cfg(unix)]
    run(&bench, &["--shell", "echo $((1+1)); kill -9 $$"])
        .failed(137)
        .says("\n2\n")
        .says("signal=SIGKILL");
    run(&bench, &["--", "no-such-program"])
        .failed(127)
        .says("command not found")
        .says("`arc node refresh box`");
    run(&bench, &["--timeout", "300ms", "--", "sleep", "60"])
        .failed(124)
        .says("timeout");
}

#[cfg(unix)]
#[test]
fn a_hidden_failure_of_a_test_counts() {
    let bench = Bench::new();
    let end = "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; finished in 0.1s";
    common::put(&bench.far, "test.sh", format!("echo '{end}'\necho done\n"));
    run(&bench, &["--", "sh", "test.sh"])
        .failed(1)
        .says("exit=0, but 1 test failed (");
    let json = run(&bench, &["--json", "--", "sh", "test.sh"])
        .failed(1)
        .json();
    let result = &json["data"]["results"][0];
    assert_eq!(result["exit_code"], 1);
    assert_eq!(result["mismatch"], "1 test failed");
    run(&bench, &["--allow-failures", "--", "sh", "test.sh"])
        .ok()
        .never_says("failed (");
}

#[test]
fn nothing_runs_if_something_is_wrong() {
    let bench = Bench::new();
    bench
        .arc(&["run", "--", "true"])
        .failed(125)
        .says("name the node with -n; there is box");
    bench
        .arc(&["run", "-n", "bo", "--", "true"])
        .failed(125)
        .says("no node is called 'bo'");
    run(&bench, &["echo $HOME"])
        .failed(125)
        .says(&format!("--shell {}", common::quoted("echo $HOME")))
        .says("nothing was run");
    run(&bench, &["-C", "gone", "--", "true"])
        .failed(125)
        .says("no such directory: gone (in ");
    let near = format!("{}/api", bench.near.display());
    run(&bench, &["-C", &near, "--", "true"])
        .failed(125)
        .says("your shell has put the home directory of this machine there")
        .says(&format!("-C {}", common::quoted("~/api")));
    run(&bench, &["--stdin", "--", "cat"]).failed(125);
    bench.arc(&["status"]).ok().never_says("#1");
}

#[test]
fn what_stands_in_the_wrong_place_is_put_right() {
    let bench = Bench::new();
    common::put(&bench.near, "work/a.txt", "a");
    run(&bench, &["--", "echo", "first"]).ok();
    for (given, expected) in [
        ("-n box run -- echo -n x", "arc run -n box -- echo -n x"),
        ("-nbox run echo x", "arc run -n box echo x"),
        ("box run echo x", "arc run -n box echo x"),
        ("-C . run -n box -- pwd", "arc run -n box -C . -- pwd"),
        ("status -n box", "arc status box"),
        ("-n box status", "arc status box"),
        ("log -n box 1", "arc log box#1"),
        ("wait 1 -n box --timeout 9s", "arc wait box#1 --timeout 9s"),
        ("push -n box work there", "arc push work box:there"),
        (
            "-C work push a.txt box:a.txt",
            "arc push work/a.txt box:a.txt",
        ),
        ("pull -n box a.txt back.txt", "arc pull box:a.txt back.txt"),
        (
            "-n box start srv -- sleep 9",
            "arc start box:srv -- sleep 9",
        ),
        ("stop -n box srv", "arc stop box:srv"),
    ] {
        let given: Vec<&str> = given.split(' ').collect();
        let output = bench.arc(&given).failed(125);
        let (_, command) = output
            .error
            .split_once("wrong place\nuse: ")
            .expect(&output.error);
        let command = common::slashes(command.trim_end()).replace(['\'', '"'], "");
        assert_eq!(command, expected, "{given:?}");
        let words: Vec<&str> = command.split(' ').skip(1).collect();
        bench.arc(&words).ok();
    }
    bench
        .arc(&["run", "box", "echo", "x"])
        .failed(125)
        .says("name the node with -n\nuse: arc run -n box echo x\n");
    bench
        .arc(&["run", "@box", "--", "echo", "x"])
        .failed(125)
        .says("use: arc run -n box -- echo x\n");
}

#[test]
fn a_directory_counts_from_the_workdir() {
    let bench = Bench::new();
    bench.put("work/api/file", "");
    let nodes = bench.near.join(".config/arc/nodes.toml");
    let text = std::fs::read_to_string(&nodes).unwrap() + "workdir = \"~/work\"\n";
    std::fs::write(&nodes, text).unwrap();
    for dir in ["api", "~/work/api", "../work/api"] {
        run(&bench, &["-C", dir, "--", "ls"])
            .ok()
            .says("/far/work/api exit=0")
            .says("\nfile\n");
    }
}

#[test]
fn arguments_arrive_as_they_are() {
    let odd = [
        "a b",
        "",
        "'",
        "\"",
        "$HOME",
        "`id`",
        "a\nb",
        "漢字 é 🦀",
        "\\",
        "*",
        "~",
        "-n",
        "--json",
        "!x",
        "#",
        "{a,b}",
        "a;b",
        "&&",
        "\t",
    ];
    if cfg!(windows) {
        let git = r"C:\Program Files\Git\bin\bash.exe";
        for settings in ["", "Shell powershell", &format!("Shell {git}")] {
            check_arguments(settings, &odd);
        }
        return;
    }
    let shells = ["bash", "zsh", "fish"].map(|name| {
        let found = std::process::Command::new(name)
            .args(["-c", "true"])
            .output();
        found.is_ok().then(|| find(name))
    });
    for shell in shells.into_iter().flatten() {
        let shell = shell.display();
        let settings = format!(
            "ForceCommand exec {shell} -c \"$SSH_ORIGINAL_COMMAND\"\nSetEnv SHELL={shell} \
             HOME=@FAR@"
        );
        check_arguments(&settings, &odd);
    }
}

fn check_arguments(settings: &str, odd: &[&str]) {
    let bench = Bench::with(Setup {
        daemon: settings,
        ..Setup::default()
    });
    let write = ["--", common::HELPER, "--write-args", "args"];
    run(&bench, &[&write[..], odd].concat()).ok();
    let expected: String = odd.iter().map(|arg| format!("{arg}\0")).collect();
    assert_eq!(bench.text("args"), expected, "{settings}");
}

#[test]
fn variables_have_an_order() {
    let bench = Bench::new();
    let nodes = bench.near.join(".config/arc/nodes.toml");
    let text = std::fs::read_to_string(&nodes).unwrap() + "env = { A = \"node\", B = \"node\" }\n";
    std::fs::write(&nodes, text).unwrap();
    bench.put(
        ".bash_profile",
        "export A=login B=login C=login PATH=$PATH:~/tools\n",
    );
    let folder = bench.far.join(if cfg!(windows) { "bin" } else { "tools" });
    let text = "#!/bin/sh\necho $A $B ${C-none} ${NEAR-none}\n";
    common::program(&folder, "tool", text);
    let mut command = bench.command(&["run", "-n", "box", "A=given tool"]);
    command.env("NEAR", "1");
    common::finish(command).ok().says(match cfg!(windows) {
        true => "\ngiven node none none\n",
        false => "\ngiven node login none\n",
    });
}

#[test]
fn long_output_is_folded_on_the_other_side() {
    let bench = Bench::new();
    run(&bench, &["--", "true"]).ok();
    let before = bench.gate.received();
    let script = "i=0; while [ $i -lt 1000 ]; do i=$((i+1)); if [ $i = 500 ]; then echo 'error: \
                  it broke'; else printf 'line %044d\\n' $i; fi; done; exit 3";
    let output = run(&bench, &["--", "sh", "-c", script]).failed(3);
    let received = bench.gate.received() - before;
    assert!(received < 20_000, "{received}");
    output
        .says("error: it broke")
        .says("[arc: ")
        .says("arc log box#2");
    let lines = bench.arc(&["log", "box#2:1-50"]).ok();
    assert_eq!(lines.out.matches("\nline ").count(), 50, "{lines:?}");
    let raw = bench.arc(&["log", "box#2", "--raw"]).ok();
    assert_eq!(raw.out.lines().count(), 1000);
    let raw = run(&bench, &["--raw", "--", "printf", "a\\033[1mb"]).ok();
    assert_eq!(raw.out, "a\x1b[1mb");
    bench
        .arc(&["log", "box#2", "--tail", "3"])
        .ok()
        .says("Lines 998-1000 of 1000");
}

#[test]
fn json_has_everything() {
    let bench = Bench::new();
    let json = run(&bench, &["--json", "--", "echo", "hi"]).ok().json();
    let result = &json["data"]["results"][0];
    assert_eq!(json["ok"], true);
    assert_eq!(json["command"], "run");
    assert_eq!(result["node"], "box");
    assert_eq!(result["run"], 1);
    assert_eq!(result["output"], "hi\n");
    assert_eq!(result["request"].as_str().unwrap().len(), 32);
    let json = run(
        &bench,
        &["--json", "--detach-after", "0", "--", "sleep", "60"],
    )
    .failed(75)
    .json();
    assert_eq!(json["next"], json!(["arc", "wait", "box#2"]));
    assert_eq!(json["data"]["results"][0]["status"], "running");
    bench.arc(&["stop", "box", "--all"]).ok();
    bench.gate.close();
    let json = run(&bench, &["--json", "--", "true"]).failed(125).json();
    assert_eq!(json["error"]["code"], "unreachable");
    assert_eq!(json["data"]["results"][0]["status"], "unreachable");
}

#[test]
fn a_script_of_this_machine_runs_there() {
    let bench = Bench::new();
    let put = |name: &str, text: &str| common::put(&bench.near, name, text);
    put("fix.sh", "echo \"$# $1\"; pwd; echo 'one $HOME'; exit 3\n");
    let run = |args: &[&str]| bench.arc(&[&["run", "-n", "box", "--script"], args].concat());
    let done = run(&["fix.sh", "--", "a b", "--json"]).failed(3);
    let far = common::in_shell(&bench.far);
    done.says("2 a b").says(&far).says("one $HOME");
    put("odd.py", "#!/bin/sh\necho \"from $0\"\n");
    run(&["odd.py"]).ok().says("from ").says("/odd.py");
    put("a.py", "import sys\nprint(sys.argv[1:])\n");
    run(&["a.py", "--", "x", ""]).ok().says("['x', '']");
    run(&["none.sh"]).failed(125).says("no such file here");
    put("a.unknown", "x");
    run(&["a.unknown"])
        .failed(125)
        .says("nothing says what runs a.unknown");

    let mut command = bench.command(&["run", "-n", "box", "--script", "-", "--", "x"]);
    let input = put("input", "echo \"input $1\"\n");
    command.stdin(std::fs::File::open(input).unwrap());
    common::finish(command).ok().says("input x");

    put("serve.sh", "echo ready; exec sleep 100\n");
    bench
        .arc(&["start", "box:srv", "--script", "serve.sh"])
        .ok();
    common::until("the service is ready", || {
        bench.arc(&["log", "box:srv"]).out.contains("ready")
    });
    bench.arc(&["stop", "box:srv"]).ok();
}

#[test]
fn an_input_reaches_the_command() {
    let bench = Bench::new();
    let given = |args: &[&str], content: &[u8]| {
        let path = bench.near.join("input");
        std::fs::write(&path, content).unwrap();
        let mut command = bench.command(args);
        command.stdin(std::fs::File::open(path).unwrap());
        common::finish(command)
    };
    let args = ["run", "-n", "box", "--", "cat"];
    let text = "one 'two' $HOME\n\u{6f22}\n";
    given(&args, text.as_bytes())
        .ok()
        .says(&format!("\n{text}"));
    given(&["run", "-n", "box", "--", "wc", "-c"], b"\xff\0\xfe")
        .ok()
        .says("3");
    given(&["run", "-n", "box", "true && cat | sort"], b"b\na\n")
        .ok()
        .says("\na\nb\n");
    given(&args, b"").ok().never_says("[arc]");
    given(&args, &vec![b'x'; (8 << 20) + 1])
        .failed(125)
        .says("larger than 8 MB");
    let script = ["run", "-n", "box", "--script", "-"];
    given(&script, b"cat; echo end\n").ok().says("\nend\n");

    let wait = ["start", "box:srv", "--wait-pattern", "ready"];
    let args = [&wait[..], &["--shell", "cat; exec sleep 100"]].concat();
    given(&args, b"ready\n").ok().says("\nready\n");
    bench.arc(&["stop", "box:srv"]).ok();

    let (reader, writer) = std::io::pipe().unwrap();
    let mut command = bench.command(&["run", "-n", "box", "--", "cat"]);
    command.stdin(reader);
    common::finish(command).ok().never_says("[arc]");
    drop(writer);
}

#[test]
fn values_from_a_file_are_not_shown() {
    let bench = Bench::new();
    bench.put("work/.env", "TOKEN='geheim-4711-abc'\nWHO=file\n");
    let nodes = bench.near.join(".config/arc/nodes.toml");
    let text = std::fs::read_to_string(&nodes).unwrap();
    std::fs::write(
        &nodes,
        text + "workdir = \"~/work\"\nenv = { WHO = \"node\", MORE = \"m\" }\n",
    )
    .unwrap();
    let show = "echo \"$WHO $MORE $TOKEN\"; test -n \"$ARC_REQUEST\" && echo tagged; exit 0";
    run(&bench, &["--shell", show])
        .ok()
        .says("node m ")
        .never_says("tagged");
    let with = ["--env-file", ".env"];
    let done = run(&bench, &[&with[..], &["--shell", show]].concat()).ok();
    done.says("file m ***").never_says("geheim");
    for args in [
        &["box#2:1-9"][..],
        &["box#2", "--raw"],
        &["box#2", "--json"],
    ] {
        let log = bench.arc(&[&["log"], args].concat()).ok();
        log.says("file m ***").never_says("geheim");
    }
    run(&bench, &["--env-file", "none", "--", "true"])
        .failed(125)
        .says("nothing was run")
        .says("work/none");
    bench.arc(&["status", "box#1"]).ok();
}
