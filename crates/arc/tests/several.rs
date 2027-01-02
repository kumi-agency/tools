mod common;

use std::process::{Child, Stdio};
use std::time::Duration;

use common::{Bench, Output, finish, until};
use serde_json::{Value, json};

fn fleet() -> Bench {
    let mut bench = Bench::new();
    bench.add("mac", "tags = [\"apple\"]");
    bench.add("arm", "tags = [\"gpu\", \"small\"]");
    bench
}

fn run(bench: &Bench, rest: &[&str]) -> Output {
    bench.arc(&[&["run"], rest].concat())
}

#[track_caller]
fn in_order(output: &Output, parts: &[&str]) {
    let mut rest = &*output.out;
    for part in parts {
        let at = rest
            .find(part)
            .unwrap_or_else(|| panic!("no '{part}' in its place: {output:#?}"));
        rest = &rest[at + part.len()..];
    }
}

fn results(json: &Value) -> Vec<(&str, &str)> {
    let results = json["data"]["results"].as_array().unwrap().iter();
    results
        .map(|result| {
            (
                result["node"].as_str().unwrap(),
                result["status"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn each_node_has_a_group_of_its_own() {
    let bench = fleet();
    let script = "for i in 1 2 3; do echo \"$HOME $i\"; sleep 0.1; done";
    let named = run(
        &bench,
        &[
            "-n", "mac", "-n", "box", "-n", "arm", "-n", "mac", "--shell", script,
        ],
    )
    .ok();
    let lines = |name: &str| {
        let home = bench.root.join(name);
        let home = common::in_shell(&home);
        format!("{home} 1\n{home} 2\n{home} 3\n\n")
    };
    let (far, mac, arm) = (lines("far"), lines("mac"), lines("arm"));
    in_order(
        &named,
        &[
            "[mac] #1 ",
            "exit=0",
            &mac,
            "[box] #1 ",
            &far,
            "[arm] #1 ",
            &arm,
        ],
    );
    assert!(
        named.out.ends_with("\n\n[arc] 3 nodes: 3 ok\n"),
        "{named:?}"
    );
    assert_eq!(named.error, "");
    let all = run(&bench, &["--all", "--", "true"]).ok();
    in_order(&all, &["[arm] #2", "[box] #2", "[mac] #2", "3 nodes: 3 ok"]);
    let tagged = run(&bench, &["--tag", "gpu", "--tag", "small", "--", "true"]).ok();
    assert!(tagged.out.starts_with("[arm] #3"), "{tagged:?}");
    assert_eq!(tagged.out.lines().count(), 1, "{tagged:?}");
    let own = arc::deploy::Platform::own().unwrap().tags()[0];
    run(&bench, &["--tag", own, "--", "true"])
        .ok()
        .says("3 nodes: 3 ok");
}

#[test]
fn a_mistake_about_the_nodes_runs_nothing() {
    let bench = fleet();
    let refused = |args: &[&str]| run(&bench, args).failed(125).says("nothing was run");
    refused(&["-n", "box", "-n", "amr", "-n", "none", "--", "true"])
        .says("no node is called 'amr'; did you mean 'arm'?")
        .says("no node is called 'none'");
    refused(&["--tag", "gpus", "--", "true"]).says("did you mean 'gpu'?");
    refused(&["--tag", "gpu", "--tag", "apple", "--", "true"]).says("all of the tags gpu, apple");
    refused(&["--all", "-n", "box", "--", "true"]).says("cannot be used with");
    refused(&["--tag", "gpu", "-n", "box", "--", "true"]).says("cannot be used with");
    refused(&["-j", "0", "--all", "--", "true"]);
    refused(&["--", "true"]).says("there is arm, box, mac\nfor all of them: --all");
    bench.arc(&["status"]).ok().never_says("#1");
}

#[test]
fn the_exit_code_tells_the_worst() {
    let bench = fleet();
    let script = "case $HOME in */mac) exit 4;; */arm) sleep 60;; esac";
    let mixed = run(
        &bench,
        &["--all", "--detach-after", "1s", "--shell", script],
    )
    .failed(4);
    in_order(
        &mixed,
        &[
            "[arm] #1",
            "[box] #1",
            "[mac] #1",
            "exit=4",
            "[arc] 3 nodes: 1 ok, 1 failed (mac), 1 still running (arm)\n",
            "      Wait:  `arc wait arm#1`\n",
        ],
    );
    bench.arc(&["stop", "arm", "--all"]).ok();
    let script = "case $HOME in */mac) exit 4;; */arm) sleep 0.5; exit 5;; esac";
    run(&bench, &["--all", "--shell", script]).failed(5);
    run(&bench, &["-n", "mac", "-n", "arm", "--shell", script]).failed(4);
    std::fs::create_dir(bench.root.join("arm/api")).unwrap();
    run(&bench, &["--all", "-C", "api", "--", "pwd"])
        .failed(125)
        .says("/arm/api\n")
        .says("[box] nothing was run: no such directory: api")
        .says("1 ok, 2 failed (box, mac)");
    run(&bench, &["--all", "--", "sh", "-c", "exit 75"])
        .failed(75)
        .says("3 failed (arm, box, mac)")
        .never_says("arc wait");
}

#[test]
fn a_node_that_does_not_answer_is_no_success() {
    let bench = fleet();
    bench.other("arm").gate.close();
    let script = ["--shell", "echo \"it's\" $HOME"];
    let call = [&["--all", "-C", "."][..], &script].concat();
    let output = run(&bench, &call).failed(125);
    in_order(
        &output,
        &[
            "[arm] unreachable: ",
            "[box] #1",
            "[mac] #1",
            "[arc] 3 nodes: 2 ok, 1 unreachable (arm)\n",
        ],
    );
    #[cfg(unix)]
    in_order(&output, &["      Retry: `arc run -n arm -C . --shell "]);
    let mut command = bench.command(&["run", "--all", "--", "cat"]);
    let input = common::put(&bench.near, "input", "text\n");
    command.stdin(std::fs::File::open(input).unwrap());
    in_order(
        &common::finish(command).failed(125),
        &[
            "[box] #2",
            "\ntext\n",
            "[mac] #2",
            "\ntext\n",
            "`arc run -n arm -- cat`, with the same input\n",
        ],
    );
    let json = run(&bench, &[&["--json"], &call[..]].concat())
        .failed(125)
        .json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"], Value::Null);
    let expected = [("arm", "unreachable"), ("box", "exited"), ("mac", "exited")];
    assert_eq!(results(&json), expected);
    assert_eq!(json["data"]["results"][0]["error"]["code"], "unreachable");
    let retry: Vec<&str> = json["data"]["retry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap())
        .collect();
    let expected = [
        &["arc", "run", "-n", "arm", "--json", "-C", "."][..],
        &script,
    ]
    .concat();
    assert_eq!(retry, expected);

    let skips = [&["--skip-offline"], &call[..]].concat();
    run(&bench, &skips)
        .ok()
        .says("[arm] unreachable: ")
        .says("2 ok, 1 unreachable (arm)");
    let json = run(&bench, &[&["--json"], &skips[..]].concat()).ok().json();
    assert_eq!(json["ok"], true);
    assert_eq!(json["data"]["results"][0]["status"], "unreachable");
    let known = std::fs::read_to_string(bench.root.join("known")).unwrap();
    let others = known.lines().filter(|line| !line.starts_with("box "));
    let others: String = others.map(|line| format!("{line}\n")).collect();
    std::fs::write(bench.root.join("known"), others).unwrap();
    bench.gate.cut();
    let unknown = ["-n", "box", "-n", "mac", "--skip-offline", "--", "true"];
    run(&bench, &unknown)
        .failed(125)
        .says("does not know the host key")
        .says("1 ok, 1 failed (box)");
    bench.gate.close();
    bench.other("mac").gate.close();
    run(&bench, &skips)
        .failed(125)
        .says("3 nodes: 0 ok, 3 unreachable (arm, box, mac)");

    if cfg!(windows) {
        return;
    }
    bench.other("arm").gate.open();
    let retry = output.out.split('`').nth(1).unwrap().to_owned();
    let host = std::fs::read_to_string(bench.root.join("host.pub")).unwrap();
    std::fs::write(bench.root.join("known"), format!("arm {host}")).unwrap();
    let words = std::process::Command::new("sh")
        .args([
            "-c",
            &format!("arc() {{ printf '%s\\0' \"$@\"; }}; {retry}"),
        ])
        .output()
        .unwrap();
    let words = String::from_utf8(words.stdout).unwrap();
    let words: Vec<&str> = words.trim_end_matches('\0').split('\0').collect();
    bench.arc(&words).ok().says("\nit's /").says("/arm\n");
}

#[test]
fn only_so_many_run_at_once() {
    let bench = fleet();
    let script = "sleep 0.6; echo done";
    let one = run(&bench, &["--all", "-j1", "--shell", script]).ok();
    assert!(one.took > Duration::from_millis(1800), "{one:?}");
    let all = run(&bench, &["--all", "--shell", script]).ok();
    assert!(all.took < Duration::from_millis(1700), "{all:?}");
    let rest = [
        "--all",
        "-j",
        "1",
        "--detach-after",
        "100ms",
        "--",
        "sleep",
        "60",
    ];
    run(&bench, &rest)
        .failed(75)
        .says("0 ok, 3 still running (arm, box, mac)")
        .says("Wait:  `arc wait arm#3 box#3 mac#3`");
    let stopped = bench.arc(&["stop", "mac", "arm", "box", "--all"]).ok();
    in_order(
        &stopped,
        &["[mac] stopped #3", "[arm] stopped #3", "[box] stopped #3"],
    );
}

#[test]
fn a_failure_can_end_the_others() {
    let bench = fleet();
    let script = "echo x >> ~/ran; case $HOME in */far) exit 3;; esac";
    let output = run(&bench, &["--all", "-j1", "--fail-fast", "--shell", script]).failed(3);
    in_order(
        &output,
        &[
            "[arm] #1",
            "[box] #1",
            "exit=3",
            "[mac] not started, because box has failed",
            "[arc] 3 nodes: 1 ok, 1 failed (box), 1 not started (mac)",
            "Retry: `arc run -n mac -j1 --fail-fast --shell",
        ],
    );
    assert!(!bench.root.join("mac/ran").exists());

    let script = "case $HOME in */far) sleep 1; exit 3;; esac; sleep 5; echo x >> ~/late";
    let output = run(&bench, &["--all", "--fail-fast", "--shell", script]).failed(3);
    assert!(output.took < Duration::from_secs(4), "{output:?}");
    in_order(
        &output,
        &[
            "[arm] #2",
            "stopped",
            "[arc] ended by --fail-fast, because box has failed",
            "[box] #2",
            "[mac] #1",
            "0 ok, 1 failed (box), 2 ended by --fail-fast (arm, mac)\n",
        ],
    );
    let json = run(
        &bench,
        &["--all", "--fail-fast", "--json", "--shell", script],
    )
    .failed(3);
    let json = json.json();
    let expected = [
        ("arm", "cancelled"),
        ("box", "exited"),
        ("mac", "cancelled"),
    ];
    assert_eq!(results(&json), expected);
    bench.arc(&["status"]).ok().never_says("running");
    for name in ["arm", "mac"] {
        assert!(!bench.root.join(name).join("late").exists());
    }

    bench.other("arm").gate.close();
    run(&bench, &["--all", "-j1", "--fail-fast", "--", "true"])
        .failed(125)
        .says("2 ok, 1 unreachable (arm)");
    run(
        &bench,
        &[
            "-n",
            "box",
            "-n",
            "mac",
            "-j1",
            "--fail-fast",
            "-C",
            "none",
            "--",
            "true",
        ],
    )
    .failed(125)
    .says("1 failed (box), 1 not started (mac)");
}

#[test]
fn nothing_follows_a_job_that_goes_on() {
    let bench = fleet();
    let args = [
        "--all",
        "-j2",
        "--fail-fast",
        "--detach-after",
        "500ms",
        "--shell",
    ];
    let script = "case $HOME in */far) sleep 60;; esac";
    let output = run(&bench, &[&args[..], &[script]].concat());
    let output = output.failed(75);
    output.says("2 ok, 1 still running (box)");
    let args = [
        "-n",
        "box",
        "-n",
        "mac",
        "-j1",
        "--fail-fast",
        "--detach-after",
        "500ms",
    ];
    run(&bench, &[&args[..], &["--", "sleep", "60"]].concat())
        .failed(125)
        .says("[mac] not started, because box still runs")
        .says("0 ok, 1 still running (box), 1 not started (mac)")
        .says("arc wait box#2")
        .says("Retry: `arc run -n mac ");

    let script = "case $HOME in */far) sleep 60;; */arm) sleep 1; exit 6;; esac";
    let args = [
        "-n",
        "box",
        "-n",
        "arm",
        "--fail-fast",
        "--detach-after",
        "1500ms",
    ];
    run(&bench, &[&args[..], &["--shell", script]].concat())
        .failed(6)
        .says("1 failed (arm), 1 ended by --fail-fast (box)");
    bench.arc(&["stop", "box", "--all"]).ok();
}

#[test]
fn all_of_them_share_the_room() {
    let bench = fleet();
    let script = "i=0; while [ $i -lt 400 ]; do i=$((i+1)); echo \"line $i of many\"; done; \
                  case $HOME in */mac) echo 'error: it broke'; exit 1;; esac";
    let sizes = |max: &str| {
        let args = ["--all", "--max-total-chars", max, "--shell", script];
        let output = run(&bench, &args).failed(1);
        assert!(
            output.out.chars().count() <= max.parse().unwrap(),
            "{output:?}"
        );
        for name in ["arm", "box", "mac"] {
            assert!(
                output.out.contains(&format!("\n\n[{name}] #"))
                    || output.out.starts_with(&format!("[{name}] #")),
                "{output:?}"
            );
            let has_hint = output.out.contains(&format!("arc log {name}#"));
            assert!(has_hint || max == "24000", "{output:?}");
        }
        output.says("error: it broke").says("2 ok, 1 failed (mac)")
    };
    sizes("24000");
    sizes("3000");
    sizes("1200");
    let most = 100 + (bench.root.to_str().unwrap().len() + 80) * 3 / 2;
    let most = most.to_string();
    let args = ["--all", "--max-total-chars", &most, "--shell", script];
    let output = run(&bench, &args)
        .failed(1)
        .says("[mac] #")
        .says("not shown");
    assert!(output.out.ends_with("2 ok, 1 failed (mac)\n"), "{output:?}");

    let args = [
        "--all",
        "--json",
        "--max-total-chars",
        "3000",
        "--shell",
        script,
    ];
    let json = run(&bench, &args).failed(1).json();
    let outputs = json["data"]["results"].as_array().unwrap().iter();
    let sizes: Vec<usize> = outputs
        .map(|result| result["output"].as_str().unwrap().chars().count())
        .collect();
    assert!(sizes.iter().sum::<usize>() <= 3000, "{sizes:?}");
    assert_eq!(json["truncated"], true);
}

#[test]
fn the_whole_output_has_groups_too() {
    let bench = fleet();
    bench.other("arm").gate.close();
    let raw = run(&bench, &["--all", "--raw", "--", "printf", "a\\033[1mb"]).failed(125);
    in_order(
        &raw,
        &[
            "[arm] unreachable: ",
            "\n\n[box] #1 ",
            "\na\x1b[1mb\n\n[mac] #1 ",
            "\na\x1b[1mb\n\n[arc] 3 nodes: 2 ok, 1 unreachable (arm)\n",
        ],
    );
}

fn start(bench: &Bench, args: &[&str]) -> Child {
    let mut command = bench.command(args);
    common::can_be_stopped(&mut command);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.spawn().unwrap()
}

fn end(child: Child) -> Output {
    let output = child.wait_with_output().unwrap();
    Output {
        exit: output.status.code().unwrap_or(-1),
        out: String::from_utf8(output.stdout).unwrap(),
        error: String::from_utf8(output.stderr).unwrap(),
        took: Duration::ZERO,
    }
}

#[test]
fn a_lost_connection_is_that_of_one_node() {
    let bench = fleet();
    let script = "echo x >> ~/ran; sleep 2; exit 0";
    let child = start(&bench, &["run", "--all", "--shell", script]);
    until("all have begun", || {
        ["far", "arm", "mac"]
            .iter()
            .all(|name| bench.root.join(name).join("ran").exists())
    });
    std::thread::sleep(Duration::from_millis(500));
    bench.other("arm").gate.close();
    bench.other("mac").gate.cut();
    let output = end(child).failed(75);
    in_order(
        &output,
        &[
            "[arm] #1 connection lost, the job goes on",
            "[box] #1",
            "[mac] #1",
            "2 ok, 1 with a lost connection (arm)\n      Wait:  `arc wait arm#1`",
        ],
    );
    bench.other("arm").gate.open();
    bench.arc(&["wait", "arm#1"]).ok();
    for name in ["far", "arm", "mac"] {
        let ran = std::fs::read_to_string(bench.root.join(name).join("ran"));
        assert_eq!(ran.unwrap(), "x\n", "{name}");
    }
}

#[test]
fn a_signal_names_all_that_goes_on() {
    let bench = fleet();
    let script = "echo x > ~/ran; case $HOME in */arm) exit 0;; esac; exec sleep 60";
    let args = [
        "run", "-n", "arm", "-n", "mac", "-n", "box", "-j", "1", "--shell", script,
    ];
    let child = start(&bench, &args);
    until("the second one has begun", || {
        bench.root.join("mac/ran").exists()
    });
    std::thread::sleep(Duration::from_millis(300));
    common::stop(&child, common::STOPS[0]);
    let output = end(child).failed(128 + common::STOPS[0]);
    assert_eq!(
        output.error,
        "[arc] interrupted, but mac#1 goes on\n      Wait: `arc wait arm#1 mac#1`\n      \
         Stop: `arc stop mac#1`\n      Nothing was run on box\n"
    );
    assert!(!bench.root.join("far/ran").exists());
    bench.arc(&["stop", "mac#1"]).ok();
}

#[test]
fn one_node_that_is_gone_does_not_hide_the_others() {
    let bench = fleet();
    let args = [
        "--all",
        "--detach-after",
        "0",
        "--shell",
        "echo $HOME; sleep 1",
    ];
    run(&bench, &args).failed(75);
    bench.other("arm").gate.close();
    let output = bench
        .arc(&["wait", "arm#1", "box#1", "mac#1", "mac#9"])
        .failed(125);
    in_order(
        &output,
        &[
            "[arm] unreachable: ",
            "[box] #1",
            "/far\n",
            "[mac] #1",
            "/mac\n",
            "[mac] mac has no job #9; the latest is #1",
            "[arc] 4 jobs: 2 ok, 1 failed (mac#9), 1 unreachable (arm#1)",
            &format!("Retry: `arc wait {}`", common::quoted("arm#1")),
        ],
    );
    let json = bench
        .arc(&["wait", "arm#1", "box#1", "--json"])
        .failed(125)
        .json();
    assert_eq!(results(&json), [("arm", "unreachable"), ("box", "exited")]);

    run(
        &bench,
        &[
            "-n",
            "box",
            "-n",
            "mac",
            "--detach-after",
            "0",
            "--",
            "sleep",
            "60",
        ],
    )
    .failed(75);
    let args = ["stop", "box#2", "arm#1", "mac#2"];
    let output = bench.arc(&args).failed(125);
    in_order(
        &output,
        &[
            "[box] stopped #2",
            "[arc] nothing was stopped on arm: unreachable: ",
            "[mac] stopped #2",
        ],
    );
    let json = bench
        .arc(&[&args[..], &["--json"]].concat())
        .failed(125)
        .json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["data"]["jobs"].as_array().unwrap().len(), 2);
    assert_eq!(json["data"]["errors"][0]["node"], json!("arm"));
    bench
        .arc(&["stop", "box#2", "none#1"])
        .failed(125)
        .says("no node is called 'none'");
}

#[test]
fn a_new_version_gets_to_all_of_them() {
    let bench = fleet();
    let mut command = bench.command(&["run", "--all", "--", "true"]);
    command.env("ARC_TEST_VERSION", "0.0.9");
    let output = finish(command).ok();
    for name in ["arm", "box", "mac"] {
        let note = format!("on {name}\n");
        assert!(output.error.contains(&note), "{output:?}");
    }
}
