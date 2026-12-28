mod common;

use std::fs;
use std::thread;
use std::time::Duration;

use common::{Bench, Output, finish};

fn of_session(bench: &Bench, session: &str, args: &[&str]) -> Output {
    let mut command = bench.command(args);
    command.env("ARC_SESSION", session);
    finish(command)
}

#[test]
fn a_service_has_a_name() {
    let bench = Bench::new();
    let start = |rest: &[&str]| bench.arc(&[&["start", "box:srv"], rest].concat());
    start(&["--", "sh", "-c", "echo ready; sleep 600"])
        .ok()
        .says("#1")
        .says("\nready\n")
        .says("arc stop box#1");
    start(&["--", "sleep", "1"])
        .failed(125)
        .says("srv still runs on box as #1")
        .says("arc stop box:srv");
    bench
        .arc(&["status", "box:srv"])
        .ok()
        .says("srv #1: running")
        .says("pid ")
        .says("sleep 600");
    bench.arc(&["log", "box:srv"]).ok().says("ready");
    bench
        .arc(&["wait", "box:srv", "--timeout", "100ms"])
        .failed(75);
    bench.arc(&["stop", "box:srv"]).ok().says("stopped srv #1");
    bench
        .arc(&["stop", "box:srv"])
        .ok()
        .says("had already ended: stopped");
    start(&["--", "sh", "-c", "echo no >&2; exit 4"])
        .failed(4)
        .says("#2")
        .says("exit=4");
    bench.arc(&["log", "box:srv"]).ok().says("\nno\n");
    bench
        .arc(&["log", "box:other"])
        .failed(125)
        .says("box has no job 'other'");
    bench
        .arc(&["log", "box#9"])
        .failed(125)
        .says("the latest is #2");
    bench
        .arc(&["start", "box:12", "--", "true"])
        .failed(125)
        .says("no name for a new job");
}

#[test]
fn a_session_only_stops_its_own_jobs() {
    let bench = Bench::new();
    let run = [
        "run",
        "-n",
        "box",
        "--detach-after",
        "0",
        "--",
        "sleep",
        "600",
    ];
    of_session(&bench, "one", &run).failed(75);
    of_session(&bench, "two", &run).failed(75);
    let status = of_session(&bench, "one", &["status"]).ok();
    status
        .says("#1 running")
        .never_says("#2")
        .says("others: 1 running in other sessions");
    of_session(&bench, "one", &["status", "--all-sessions"])
        .ok()
        .says("#2 running")
        .says("(session two on ");
    of_session(&bench, "one", &["stop", "box#2"])
        .failed(125)
        .says("#2 belongs to session two on ")
        .says("arc stop box#2 --force");
    of_session(&bench, "one", &["stop", "box", "--all"])
        .ok()
        .says("stopped #1")
        .never_says("#2");
    of_session(&bench, "one", &["stop", "box", "--all"])
        .ok()
        .says("nothing of this session runs");
    of_session(&bench, "one", &["status", "box#2"])
        .ok()
        .says("#2: running");
    of_session(&bench, "one", &["stop", "box#2", "--force"])
        .ok()
        .says("stopped #2");
    of_session(&bench, "one", &["stop", "box"])
        .failed(125)
        .says("arc stop box --all");
}

#[test]
fn a_node_with_jobs_is_not_forgotten_by_accident() {
    let bench = Bench::new();
    bench.arc(&["start", "box:srv", "--", "sleep", "600"]).ok();
    bench
        .arc(&["node", "rm", "box"])
        .failed(125)
        .says("srv #1")
        .says("--force");
    bench.arc(&["stop", "box:srv"]).ok();
    bench.arc(&["node", "rm", "box"]).ok();

    let bench = Bench::new();
    bench.gate.close();
    bench
        .arc(&["node", "rm", "box"])
        .failed(125)
        .says("--force");
    bench.arc(&["node", "rm", "box", "--force"]).ok();
}

#[test]
fn several_jobs_are_waited_for_at_once() {
    let bench = Bench::new();
    for line in ["sleep 1 && echo one", "sleep 1 && false"] {
        bench
            .arc(&["run", "-n", "box", "--detach-after", "0", line])
            .failed(75);
    }
    let output = bench.arc(&["wait", "box#1", "box#2"]).failed(1);
    assert!(output.took < Duration::from_millis(1900), "{output:?}");
    assert!(output.out.find("one") < output.out.find("#2"), "{output:?}");
}

#[test]
fn jobs_survive_an_upgrade() {
    let bench = Bench::new();
    let line = "echo old; sleep 2; echo end; exit 5";
    let mut old = bench.command(&["run", "-n", "box", "--detach-after", "0", "--shell", line]);
    old.env("ARC_TEST_VERSION", "0.0.9");
    finish(old).failed(75).says("installed runner");
    assert!(bench.far.join(".local/share/arc/runners/0.0.9").exists());
    bench.arc(&["log", "box#1"]).ok().says("\nold\n");
    let service = ["start", "box:srv", "--", "sleep", "600"];
    let mut old = bench.command(&service);
    old.env("ARC_TEST_VERSION", "0.0.9");
    finish(old).ok();
    bench.arc(&["wait", "box#1"]).failed(5).says("\nold\nend\n");
    bench.arc(&["stop", "box:srv"]).ok().says("stopped srv #2");
}

#[test]
fn nobody_has_to_ask_for_a_service() {
    let bench = Bench::new();
    bench.arc(&["start", "box:srv", "--", "sleep", "600"]).ok();
    let old = std::time::SystemTime::now() - Duration::from_secs(365 * 24 * 3600);
    let mut folders = vec![bench.far.join(".local/state/arc")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path.clone());
            }
            make_old(&path, old);
        }
    }
    bench.arc(&["status"]).ok().says("srv #1 running");
    thread::sleep(Duration::from_millis(700));
    bench.arc(&["status"]).ok().says("srv #1 running");
    bench.arc(&["log", "box:srv"]).ok();
    bench.arc(&["stop", "box:srv"]).ok().says("stopped srv #1");
}

#[test]
fn a_service_is_waited_for_until_it_is_ready() {
    let bench = Bench::new();
    let start = |args: &[&str]| bench.arc(&[&["start"], args].concat());
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port().to_string()
    };
    bench.put("server.py", common::SERVER);
    let web = format!("sleep 1; echo up; exec python3 server.py {port} 404");
    let begun = start(&["box:web", "--wait-port", &port, "--shell", &web]).ok();
    assert!(begun.took.as_millis() > 900, "{begun:?}");
    begun.says("[arc] ready after ").says("up\n");
    start(&["box:other", "--wait-port", &port, "--", "sleep", "9"])
        .failed(125)
        .says(&port);
    let url = format!("http://127.0.0.1:{port}/none");
    bench.arc(&["stop", "box:web"]).ok();
    let args = [
        "box:web",
        "--wait-http",
        &url,
        "--wait-timeout",
        "2s",
        "--json",
    ];
    let late = start(&[&args[..], &["--shell", &web]].concat())
        .failed(75)
        .json();
    let result = &late["data"]["results"][0];
    assert_eq!(result["ready"], false, "{late}");
    assert!(
        result["last_answer"].as_str().unwrap().contains("404"),
        "{late}"
    );
    bench.arc(&["stop", "box:web"]).ok();

    let line = ["--wait-pattern", "^listening", "--shell"];
    start(&[&["box:a"], &line[..], &["echo listening; exec sleep 60"]].concat())
        .ok()
        .says("ready after");
    start(&[&["box:b"], &line[..], &["echo oh"]].concat())
        .failed(1)
        .says("ended before it was ready");
    start(&["box:c", "--wait-timeout", "2s", "--", "true"]).failed(125);
    start(&["box:c", "--wait-pattern", "(", "--", "true"]).failed(125);
    bench.arc(&["stop", "box", "--all"]).ok();
}

fn make_old(path: &std::path::Path, time: std::time::SystemTime) {
    if cfg!(windows) && path.is_dir() {
        return;
    }
    let mut options = fs::File::options();
    let file = options.read(true).write(!path.is_dir()).open(path);
    file.unwrap().set_modified(time).unwrap();
}

fn make_newer(path: &std::path::Path) {
    let text = fs::read_to_string(path).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["schema"] = 99.into();
    fs::write(path, json.to_string()).unwrap();
}

#[test]
fn a_newer_version_is_left_alone() {
    let bench = Bench::new();
    let state = bench.far.join(".local/state/arc");
    let refused = |args: &[&str]| {
        let output = bench
            .arc(args)
            .failed(125)
            .says("only a newer version of arc");
        output.says("update it on the machine")
    };
    let service = ["start", "box:srv", "--", "sleep", "60"];
    bench.arc(&service).ok();
    let entries = fs::read_dir(state.join("requests")).unwrap();
    let entry = entries.map(|entry| entry.unwrap().path()).next().unwrap();
    let request = entry.file_stem().unwrap().to_str().unwrap().to_owned();
    let before = fs::read(&entry).unwrap();
    make_newer(&entry);
    refused(&["wait", "box", "--request", &request]);
    refused(&["log", "box:srv"]);
    refused(&service).says("nothing was run");
    bench.arc(&["log", "box#1"]).ok();
    bench
        .arc(&["stop", "box#1"])
        .failed(125)
        .says("unknown session");
    let old = std::time::SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
    for path in [&entry, &state.join("swept")] {
        make_old(path, old);
    }
    bench.arc(&["status"]).ok();
    assert!(entry.exists());

    fs::write(&entry, before).unwrap();
    bench.arc(&["stop", "box:srv"]).ok();
    make_newer(&state.join("jobs/main/runs/1.json"));
    refused(&["log", "box#1"]);
    refused(&["wait", "box:srv"]);
    refused(&["status", "box"]);
    refused(&["node", "rm", "box"]);
    bench
        .arc(&["run", "-n", "box", "--", "echo", "hi"])
        .ok()
        .says("hi");
}

#[test]
fn a_service_that_has_ended_with_75_has_failed() {
    let bench = Bench::new();
    let fails = ["--shell", "echo out; exit 75"];
    let start = |more: &[&str]| bench.arc(&[&["start", "box:srv"], more, &fails[..]].concat());
    start(&[]).failed(75).says("exit=75");
    let json = start(&["--json"]).failed(75).json();
    assert_eq!(
        (&json["ok"], &json["data"]["exit_code"]),
        (&false.into(), &75.into())
    );
    assert_eq!(json["data"]["results"][0]["status"], "exited", "{json}");

    bench
        .arc(&["run", "-n", "box", "--raw", fails[0], fails[1]])
        .failed(75)
        .says("out");
    let raw = bench.arc(&["run", "-n", "box", "--raw", fails[0], fails[1]]);
    assert_eq!(raw.out, "out\n");
    let three = bench
        .arc(&["run", "-n", "box", "--shell", "exit 3"])
        .failed(3);
    let number = three.out.split(['#', ' ']).nth(2).unwrap().to_owned();
    let three = format!("box#{number}");
    bench.arc(&["wait", "box:srv", &three]).failed(75);
    bench.arc(&["wait", &three, "box:srv"]).failed(3);
}

#[test]
fn a_service_that_runs_is_a_success() {
    let bench = Bench::new();
    let start = ["start", "box:srv", "--json", "--", "sleep", "60"];
    let json = bench.arc(&start).ok().json();
    assert_eq!(
        (&json["ok"], &json["data"]["exit_code"]),
        (&true.into(), &0.into())
    );
    let result = &json["data"]["results"][0];
    assert_eq!(
        (&result["status"], &result["exit_code"]),
        (&"running".into(), &().into())
    );
    bench
        .arc(&["wait", "box:srv", "--timeout", "100ms"])
        .failed(75);
    bench.arc(&["stop", "box:srv"]).ok();
}
