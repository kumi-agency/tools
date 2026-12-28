mod common;

use std::fs;

use common::{Bench, Setup};

fn add(bench: &Bench, rest: &[&str]) -> common::Output {
    bench.arc(&[&["node", "add", "box", "box"], rest].concat())
}

#[test]
fn a_node_is_checked_and_kept() {
    let bench = Bench::without_node(Setup {
        is_bare: true,
        ..Setup::default()
    });
    bench.arc(&["node", "ls"]).ok().says("no nodes yet");
    fs::create_dir(bench.far.join("work")).unwrap();
    add(
        &bench,
        &[
            "--workdir",
            "~/work",
            "--tag",
            "gpu",
            "--env",
            "TOKEN=hunter2",
        ],
    )
    .ok()
    .says("installed runner")
    .says("added box")
    .says("/far/work")
    .says("gpu");
    assert!(bench.runner().is_file());
    let list = bench.arc(&["node", "ls"]).ok();
    list.says("[box] box ")
        .says("workdir ~/work env TOKEN")
        .never_says("hunter2");
    add(&bench, &[]).failed(125).says("--force");
    add(&bench, &["--force"]).ok().never_says("installed");
    bench.arc(&["node", "rm", "box"]).ok();
    bench
        .arc(&["node", "rm", "box"])
        .failed(125)
        .says("no node is called 'box'");
}

#[test]
fn a_login_that_would_ask_is_refused_at_once() {
    let bench = Bench::without_node(Setup::default());
    fs::write(bench.root.join("known"), "").unwrap();
    let refused = add(&bench, &[])
        .failed(125)
        .says("host key")
        .says("ssh box");
    assert!(refused.took.as_secs() < 5, "{refused:?}");
    bench.arc(&["node", "ls"]).ok().says("no nodes yet");

    let bench = Bench::without_node(Setup::default());
    fs::write(bench.root.join("authorized"), "").unwrap();
    let refused = add(&bench, &[])
        .failed(125)
        .says("without asking")
        .says("ssh box");
    assert!(refused.took.as_secs() < 5, "{refused:?}");

    let bench = Bench::new();
    bench.gate.close();
    bench
        .arc(&["node", "doctor", "box"])
        .failed(125)
        .says("FAIL ssh")
        .says("-    survival");
}

#[test]
fn a_doctor_looks_at_everything() {
    let bench = Bench::new();
    let checked = bench
        .arc(&["node", "doctor", "box"])
        .ok()
        .says("all is well");
    assert_eq!(checked.out.matches("  ok ").count(), 6, "{checked:?}");
    let nodes = bench.near.join(".config/arc/nodes.toml");
    let text = fs::read_to_string(&nodes).unwrap() + "workdir = \"gone\"\n";
    fs::write(&nodes, text).unwrap();
    let json = bench
        .arc(&["node", "doctor", "box", "--json"])
        .failed(125)
        .json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["data"]["checks"][4]["ok"], false);
    assert_eq!(json["data"]["checks"][5]["ok"], true);
}

#[cfg(unix)]
fn variables(bench: &Bench) -> serde_json::Value {
    let path = bench.far.join(".local/state/arc/environment.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[cfg(unix)]
#[test]
fn variables_come_from_the_login_shell() {
    let bench = Bench::new();
    let noise = "echo noise; echo more >&2\n";
    bench.put(".bashrc", format!("{noise}export FROM_RC=1\n"));
    bench.put(
        ".bash_profile",
        format!("{noise}export FROM_PROFILE='a  b'\n. ~/.bashrc\n"),
    );
    bench
        .arc(&["node", "refresh", "box"])
        .ok()
        .never_says("noise");
    let read = variables(&bench).to_string();
    assert!(read.contains(r#"["FROM_PROFILE","a  b"]"#), "{read}");
    assert!(read.contains("FROM_RC"), "{read}");
    for own in ["SSH_CONNECTION", "SHLVL", "\"_\""] {
        assert!(!read.contains(own), "{own} in {read}");
    }
}

#[cfg(unix)]
#[test]
fn a_login_shell_that_hangs_only_costs_time() {
    let bench = Bench::new();
    bench.put(
        ".bash_profile",
        "case $- in *i*) sleep 600;; esac\nexport A=1\n",
    );
    bench.arc(&["node", "refresh", "box"]).ok();
    assert!(variables(&bench).to_string().contains(r#"["A","1"]"#));
    bench.put(".bash_profile", "sleep 600\n");
    let failed = bench
        .arc(&["node", "refresh", "box"])
        .failed(125)
        .says("not known");
    assert!(failed.took.as_secs() < 15, "{failed:?}");
}
