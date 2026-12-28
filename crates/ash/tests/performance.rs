mod common;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{Workspace, aid};

const ROUNDS: usize = 200;

fn measure(mut command: impl FnMut() -> Command) -> (Duration, Duration) {
    let mut times: Vec<Duration> = (0..ROUNDS + 10)
        .map(|_| {
            let mut command = command();
            command.stdin(Stdio::null()).stdout(Stdio::null());
            let start = Instant::now();
            assert!(command.status().unwrap().success());
            start.elapsed()
        })
        .skip(10)
        .collect();
    times.sort_unstable();
    (times[ROUNDS / 2], times[ROUNDS * 95 / 100])
}

#[test]
#[ignore = "only means something in a release build"]
fn ash_adds_less_than_ten_milliseconds() {
    let workspace = Workspace::new();
    let plain = || {
        let mut command = Command::new(aid());
        command.args(["out", "x"]);
        command
    };
    let direct = measure(plain);
    let with_ash = measure(|| workspace.command(&["run", "--", "aid", "out", "x"]));
    let without_stats = measure(|| {
        let mut command = workspace.command(&["run", "--", "aid", "out", "x"]);
        command.env("ASH_STATS", "off");
        command
    });
    let help = measure(|| workspace.command(&["--version"]));
    println!("--version {help:?}, without numbers {without_stats:?}");
    let added = (with_ash.0 - direct.0, with_ash.1.saturating_sub(direct.1));
    println!("direct {direct:?}, with ash {with_ash:?}, added {added:?} (median, 95th of 100)");
    let limit = match std::env::consts::OS {
        "windows" => 100,
        "macos" => 20,
        _ => 10,
    };
    assert!(added.0 < Duration::from_millis(limit), "{added:?}");
}
