mod common;

use std::fs;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{Bench, Output, until};

const JOB: &str = "echo begun >> ~/begun; for i in 1 2 3; do sleep 1; echo step $i; done; exit 3";

fn job(bench: &Bench) -> Command {
    bench.command(&["run", "-n", "box", "--shell", JOB])
}

fn start(mut command: Command) -> Child {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn end(mut child: Child) -> Output {
    let start = Instant::now();
    let (mut out, mut error) = (String::new(), String::new());
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut error)
        .unwrap();
    let exit = child.wait().unwrap().code().unwrap_or(-1);
    Output {
        exit,
        out,
        error,
        took: start.elapsed(),
    }
}

fn begins(bench: &Bench) {
    until("the job begins", || bench.far.join("begun").exists());
    thread::sleep(Duration::from_millis(500));
}

fn signal(child: &Child, signal: i32) {
    unsafe { libc::kill(child.id() as i32, signal) };
}

fn has_result(bench: &Bench, job: &str) {
    bench
        .arc(&["wait", job])
        .failed(3)
        .says("exit=3")
        .says("step 1\nstep 2\nstep 3\n");
    assert_eq!(bench.text("begun"), "begun\n");
}

#[test]
fn a_connection_that_breaks_is_made_anew() {
    let bench = Bench::new();
    let child = start(job(&bench));
    begins(&bench);
    bench.gate.cut();
    let output = end(child).failed(3).says("step 3").says("exit=3");
    assert!(output.took < Duration::from_secs(6), "{output:?}");
    assert_eq!(bench.text("begun"), "begun\n");
}

#[test]
fn a_network_that_stays_away_leaves_the_job_alone() {
    let bench = Bench::new();
    let child = start(job(&bench));
    begins(&bench);
    bench.gate.close();
    let output = end(child).failed(75);
    assert_eq!(
        output.out,
        "[box] #1 connection lost, the job goes on\n[arc] Wait: `arc wait box#1`\n"
    );
    assert!(output.took < Duration::from_secs(13), "{output:?}");
    bench.gate.open();
    has_result(&bench, "box#1");
}

#[test]
fn a_cable_that_is_pulled_out_is_noticed() {
    let bench = Bench::new();
    let child = start(job(&bench));
    begins(&bench);
    bench.gate.freeze();
    let output = end(child).failed(75).says("connection lost");
    assert!(output.took < Duration::from_secs(30), "{output:?}");
    bench.gate.open();
    has_result(&bench, "box#1");
}

#[test]
fn a_signal_ends_arc_and_not_the_job() {
    for (number, name) in [(libc::SIGTERM, "TERM"), (libc::SIGINT, "INT")] {
        let bench = Bench::new();
        let child = start(job(&bench));
        begins(&bench);
        thread::sleep(Duration::from_millis(200));
        signal(&child, number);
        end(child)
            .failed(128 + number)
            .says("box#1 goes on")
            .says("`arc wait box#1`")
            .says("`arc stop box#1`");
        eprintln!("SIG{name}");
        has_result(&bench, "box#1");
    }
}

#[test]
fn a_killed_client_is_no_loss() {
    let bench = Bench::new();
    let child = start(job(&bench));
    begins(&bench);
    signal(&child, libc::SIGKILL);
    end(child);
    bench.arc(&["status", "box"]).ok().says("#1 running");
    has_result(&bench, "box#1");
}

#[test]
fn a_request_runs_at_most_once() {
    let bench = Bench::new();
    bench.arc(&["run", "-n", "box", "--", "true"]).ok();
    bench.gate.cut();
    let whole = bench.arc(&["run", "-n", "box", "--", "true"]).ok().took;
    let mut lost = 0;
    let count = 40;
    for index in 0..count {
        let line = format!("echo x >> ~/once-{index}");
        let child = start(bench.command(&["run", "-n", "box", "--shell", &line]));
        thread::sleep(whole.mul_f64(0.75 + 0.4 * f64::from(index) / f64::from(count)));
        bench.gate.cut();
        let output = end(child);
        let ran = std::fs::read_to_string(bench.far.join(format!("once-{index}")));
        let ran = ran.unwrap_or_default();
        assert!(ran.len() <= 2, "{index}: {ran:?}");
        match output.exit {
            0 => assert_eq!(ran, "x\n", "{index}: {output:?}"),
            125 => {
                assert_eq!(ran, "", "{index}: {output:?}");
                lost += 1;
            }
            _ => panic!("{index}: {output:?}"),
        }
    }
    eprintln!("{lost} of {count} never began");
    assert!(lost < count);
}

#[test]
fn a_killed_runner_starts_nothing_twice() {
    let bench = Bench::new();
    bench.arc(&["run", "-n", "box", "--", "true"]).ok();
    let points = [
        ("before", 1),
        ("registered", 0),
        ("started", 1),
        ("noted", 1),
        ("told", 1),
    ];
    for (point, count) in points {
        bench.put(".local/state/arc/kill-at", point);
        let line = format!("echo x >> ~/once-{point}; echo done");
        let output = bench.arc(&["run", "-n", "box", "--shell", &line]);
        assert!(
            !bench.far.join(".local/state/arc/kill-at").exists(),
            "{point}"
        );
        let ran = std::fs::read_to_string(bench.far.join(format!("once-{point}")));
        assert_eq!(
            ran.unwrap_or_default(),
            "x\n".repeat(count),
            "{point}: {output:?}"
        );
        match count {
            0 => output.failed(125).says("call arc again"),
            _ => output.ok().says("\ndone\n"),
        };
    }
}

#[test]
fn a_service_whose_start_nobody_has_confirmed_is_no_success() {
    let bench = Bench::new();
    let slow = "echo >> ~/read; sleep 3\n";
    for file in [".profile", ".zprofile"] {
        bench.put(file, slow);
    }
    let start = |more: &[&str]| {
        let mut command =
            bench.command(&[&["start", "box:srv"], more, &["--", "sleep", "60"]].concat());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    };
    let children = [start(&[]), start(&["--json"])];
    let has_read = || fs::read(bench.far.join("read")).is_ok_and(|marks| marks.len() >= 2);
    until("both are about to start", has_read);
    bench.gate.close();
    let [text, json] = children.map(end);
    text.failed(75)
        .says("may not have started")
        .says("arc wait box --request ");
    let json = json.failed(75).json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["data"]["exit_code"], 75);
    assert_eq!(json["data"]["results"][0]["status"], "connection_lost");
    bench.gate.open();
    bench.arc(&["stop", "box", "--all"]).ok();
}
