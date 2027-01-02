#![cfg(unix)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use arc::deploy::{Platform, sum_of};
use common::{Bench, Output, Setup, finish};

const TOOLS: [&str; 4] = ["ard", "aed", "arc", "aui"];

fn tool(name: &str, version: &str) -> String {
    format!(
        "#!/bin/sh\ncase \"$1 $2\" in\n'--version ') echo '{name} {version}' ;;\n\
         'skills guide') echo 'guide of {version}' ;;\n'shims '*) echo {version} > \"$2/made\" ;;\n\
         'node refresh') [ \"$3\" != gone ] && echo {version} > \"$HOME/refreshed\" ;;\nesac\n"
    )
}

fn release(releases: &Path, set: &str, tools: &[(&str, &str)]) {
    let target = Platform::own().unwrap().target();
    let mut list = format!("tools {set}\nard 9.9.9 another-system 00\n");
    for (name, version) in tools {
        let folder = releases.join(format!("download/{name}-v{version}"));
        let package = format!("{name}-{version}-{target}");
        common::put(&folder, &format!("{package}/{name}"), tool(name, version));
        common::executable(&folder.join(&package).join(name));
        let archive = format!("{package}.tar.gz");
        let mut tar = Command::new("tar");
        tar.args(["-czf", &archive, &package]).current_dir(&folder);
        finish(tar).ok();
        let sum = sum_of(&folder.join(&archive)).unwrap();
        list += &format!("{name} {version} {target} {sum}\n");
    }
    for folder in ["latest/download", &format!("download/tools-v{set}")] {
        common::put(&releases.join(folder), "packages", &list);
    }
}

fn before(folders: &[PathBuf]) -> OsString {
    let path = std::env::var_os("PATH").unwrap();
    let path = folders.iter().cloned().chain(std::env::split_paths(&path));
    std::env::join_paths(path).unwrap()
}

struct Machine {
    bench: Bench,
    releases: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let bench = Bench::without_node(Setup::default());
        let releases = bench.root.join("my releases");
        fs::create_dir_all(&releases).unwrap();
        Self { bench, releases }
    }

    fn upgrade(&self, rest: &[&str]) -> Output {
        let from = self.releases.to_str().unwrap();
        let mut args = vec!["upgrade"];
        args.extend(rest);
        if !rest.contains(&"--back") {
            args.extend(["--from", from]);
        }
        let mut command = self.bench.command(&args);
        let path = [self.path(".local/bin"), self.path("bin")];
        command.env("PATH", before(&path));
        finish(command)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.bench.near.join(name)
    }

    fn versions(&self) -> Vec<String> {
        let version = |name: &&str| {
            let program = self.path(".local/bin").join(name);
            let output = Command::new(program).arg("--version").output().ok()?;
            Some(String::from_utf8(output.stdout).unwrap().trim().to_owned())
        };
        TOOLS.iter().filter_map(version).collect()
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }
}

const GUIDE: &str = ".claude/skills/agent-tools/SKILL.md";

#[test]
fn programs_of_before_are_replaced_at_once_and_come_back() {
    let machine = Machine::new();
    for name in ["ard", "aed", "arc"] {
        let program = common::put(&machine.path(".local/bin"), name, tool(name, "0.5.1"));
        common::executable(&program);
    }
    for name in ["ard", "ash"] {
        let text = format!("---\nname: {name}\n---\n");
        common::put(
            &machine.path(".claude/skills"),
            &format!("{name}/SKILL.md"),
            text,
        );
    }
    common::put(&machine.path(".claude/skills"), "arc/SKILL.md", "my own\n");
    common::put(
        &machine.path(".claude"),
        "settings.json",
        "{\"x\": \"ash handover --hook\"}",
    );
    fs::create_dir_all(machine.path(".ard/shims")).unwrap();
    let all = [
        ("ard", "0.6.0"),
        ("aed", "0.6.0"),
        ("arc", "0.6.0"),
        ("aui", "0.1.0"),
    ];
    release(&machine.releases, "0.6.0", &all);

    machine
        .upgrade(&[])
        .ok()
        .says("[arc] now 0.6.0, before 0.5.1: aed, arc, ard, aui\n")
        .says("a hook that calls `ash handover`, which is gone")
        .never_says("PATH");
    let new = ["ard 0.6.0", "aed 0.6.0", "arc 0.6.0", "aui 0.1.0"];
    assert_eq!(machine.versions(), new);
    assert_eq!(machine.text(GUIDE), "guide of 0.6.0\n");
    assert_eq!(machine.text(".ard/shims/made"), "0.6.0\n");
    assert!(!machine.path(".claude/skills/ard").exists());
    assert!(!machine.path(".claude/skills/ash").exists());
    assert_eq!(machine.text(".claude/skills/arc/SKILL.md"), "my own\n");

    machine
        .upgrade(&[])
        .ok()
        .says("[arc] 0.6.0 is installed: aed, arc, ard, aui\n");

    fs::remove_dir_all(&machine.releases).unwrap();
    machine
        .upgrade(&["--back"])
        .ok()
        .says("[arc] now 0.5.1, before 0.6.0: aed, arc, ard\n");
    assert_eq!(machine.versions(), ["ard 0.5.1", "aed 0.5.1", "arc 0.5.1"]);
    assert_eq!(machine.text(GUIDE), "guide of 0.5.1\n");
    machine
        .upgrade(&["--back"])
        .ok()
        .says("now 0.6.0, before 0.5.1");
    assert_eq!(machine.versions(), new);
}

#[test]
fn what_goes_wrong_on_the_way_changes_nothing() {
    let machine = Machine::new();
    machine
        .upgrade(&["--back"])
        .failed(125)
        .says("no earlier version here");
    release(
        &machine.releases,
        "1.0.0",
        &[("ard", "1.0.0"), ("arc", "1.0.0")],
    );
    machine
        .upgrade(&[])
        .ok()
        .says("1.0.0 is installed: arc, ard");
    let old = ["ard 1.0.0", "arc 1.0.0"];
    assert_eq!(machine.versions(), old);

    let all = [("ard", "1.1.0"), ("arc", "1.1.0")];
    let archive = |version: &str| {
        let target = Platform::own().unwrap().target();
        let folder = machine.releases.join(format!("download/arc-v{version}"));
        folder.join(format!("arc-{version}-{target}.tar.gz"))
    };
    let unchanged = |problem: &str| {
        machine
            .upgrade(&[])
            .failed(125)
            .says("nothing was changed")
            .says(problem);
        assert_eq!(machine.versions(), old, "{problem}");
        assert_eq!(machine.text(GUIDE), "guide of 1.0.0\n");
        let entries = fs::read_dir(machine.path(".local/share/agent-tools")).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<String> = names.collect();
        names.sort();
        assert_eq!(names, ["1.0.0", "current", "lock"], "{problem}");
    };
    release(&machine.releases, "1.1.0", &all);
    let whole = fs::read(archive("1.1.0")).unwrap();
    fs::write(archive("1.1.0"), &whole[..whole.len() / 2]).unwrap();
    unchanged("does not have the sum");
    fs::remove_file(archive("1.1.0")).unwrap();
    unchanged("cannot download");
    release(
        &machine.releases,
        "1.1.0",
        &[("ard", "1.1.0"), ("arc", "1.1.0-x")],
    );
    let list = machine.releases.join("latest/download/packages");
    let text = fs::read_to_string(&list).unwrap();
    fs::write(&list, text.replace("arc 1.1.0-x", "arc 1.0.0")).unwrap();
    unchanged("does not have the sum");
    fs::write(&list, "<html>\n").unwrap();
    unchanged("is no list of packages");
    fs::write(&list, "tools 1.1.0\nard 1.1.0 another-system 00\n").unwrap();
    unchanged("has no package for");

    machine
        .upgrade(&["--to", "1.1.0-none"])
        .failed(125)
        .says("cannot download");
    release(&machine.releases, "1.1.0", &all);
    machine
        .upgrade(&["--to", "1.1.0"])
        .ok()
        .says("now 1.1.0, before 1.0.0");
}

#[test]
fn nodes_get_the_new_runner_and_can_renew_their_own_tools() {
    let machine = Machine::new();
    release(
        &machine.releases,
        "1.0.0",
        &[("ard", "1.0.0"), ("arc", "1.0.0")],
    );
    let target = Platform::own().unwrap().target();
    let node = |name: &str| format!("[nodes.{name}]\nssh = \"box\"\nplatform = \"{target}\"\n");
    let nodes = machine.path(".config/arc/nodes.toml");
    fs::create_dir_all(nodes.parent().unwrap()).unwrap();
    fs::write(&nodes, node("box") + &node("gone")).unwrap();
    machine
        .upgrade(&[])
        .ok()
        .says("ready on nodes, too: box\n")
        .says("does not answer: gone; the next call renews it there\n");
    assert_eq!(machine.text("refreshed"), "1.0.0\n");

    let far = |name: &str| machine.bench.far.join(".local/bin").join(name);
    assert!(!far("ard").exists());
    machine
        .upgrade(&["box"])
        .ok()
        .says("[arc] 1.0.0 is installed: arc, ard\n");
    assert!(far("ard").exists());
    machine
        .upgrade(&["box", "--back"])
        .failed(125)
        .says("no earlier version here");
    fs::write(
        &nodes,
        node("box") + &node("win").replace(target, "x86_64-pc-windows-msvc"),
    )
    .unwrap();
    machine
        .upgrade(&["win"])
        .failed(125)
        .says("win has Windows");
}

#[test]
fn a_program_that_comes_first_in_the_path_is_named() {
    let machine = Machine::new();
    release(&machine.releases, "1.0.0", &[("ard", "1.0.0")]);
    let call = |path: &[PathBuf]| {
        let from = machine.releases.to_str().unwrap();
        let mut command = machine.bench.command(&["upgrade", "--from", from]);
        command.env("PATH", before(path));
        finish(command).ok()
    };
    call(&[]).says("~/.local/bin is not in PATH");
    let other = common::put(&machine.path("other"), "ard", tool("ard", "0.1.0"));
    let own = machine.path(".local/bin");
    let hint = format!("{} comes first in PATH", other.display());
    call(&[machine.path("other"), own.clone()]).says(&hint);
    call(&[own, machine.path("other")]).never_says("PATH");
}
