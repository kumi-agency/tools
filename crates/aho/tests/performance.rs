mod common;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{aho, directory};

fn times(mut command: impl FnMut() -> Command) -> Vec<Duration> {
    let run = |_| {
        let mut command = command();
        command.stdout(Stdio::null());
        let start = Instant::now();
        assert!(matches!(command.status().unwrap().code(), Some(0 | 1)));
        start.elapsed()
    };
    let mut times: Vec<Duration> = (0..100).map(run).collect();
    times.sort();
    times
}

#[test]
#[ignore = "measures time"]
fn a_list_of_500_notes_about_100_files_takes_less_than_1_s() {
    let dir = directory("performance_notes");
    let state = directory("performance_notes_state");
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ard/tests/samples");
    let source = std::fs::read_to_string(samples.join("sample.ts")).unwrap();
    let functions = |file: usize, above: &str| {
        let own = (0..5).map(|n| format!("function own{n}() {{\n  return {file};\n}}\n"));
        above.to_owned() + &source.repeat(5) + &own.collect::<String>()
    };
    let mut notes = String::new();
    for file in 0..100 {
        std::fs::write(dir.join(format!("f{file}.ts")), functions(file, "")).unwrap();
        for n in 0..5 {
            notes += &format!(
                "{{\"path\":\"f{file}.ts\",\"symbol\":\"own{n}\",\"text\":\"note {n}\"}}\n"
            );
        }
    }
    let input = dir.join("notes.jsonl");
    std::fs::write(&input, notes).unwrap();
    let command = |args: &[&str]| {
        let mut command = aho(args);
        command.current_dir(&dir).env("ARD_STATE_DIR", &state);
        command
    };
    let mut add = command(&["add", "-"]);
    add.stdin(std::fs::File::open(&input).unwrap());
    assert!(add.stdout(Stdio::null()).status().unwrap().success());
    let list = ["notes", "--json", "--max-chars", "1000000"];
    let unchanged = times(|| command(&list))[94];
    for file in 0..100 {
        std::fs::write(dir.join(format!("f{file}.ts")), functions(file, "// new\n")).unwrap();
    }
    let output = command(&list).output().unwrap();
    let output: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output["data"]["counts"]["moved"], 500);
    let changed = times(|| command(&list))[94];
    let lines = functions(0, "").lines().count();
    println!(
        "p95 of 100 runs: 500 notes about 100 files of {lines} lines, unchanged {unchanged:.2?}, \
         all changed {changed:.2?}"
    );
    assert!(changed < Duration::from_secs(1), "{changed:?}");
}
