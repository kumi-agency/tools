mod common;

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::Path;
use std::process::Command;

use arc::deploy::Platform;
use arc::model::VERSION;
use common::{Bench, Setup, finish};

fn bare() -> Bench {
    Bench::with(Setup {
        is_bare: true,
        ..Setup::default()
    })
}

fn is_clean(bench: &Bench) -> bool {
    let folder = bench.runner().parent().unwrap().to_owned();
    fs::read_dir(folder).is_ok_and(|entries| {
        let names = entries.map(|entry| entry.unwrap().file_name());
        names
            .into_iter()
            .all(|name| !name.to_string_lossy().contains("new"))
    })
}

#[test]
fn a_missing_runner_is_installed_by_any_call() {
    let bench = bare();
    bench
        .arc(&["node", "refresh", "box"])
        .ok()
        .says(&format!("installed runner {VERSION} on box"));
    bench
        .arc(&["node", "refresh", "box"])
        .ok()
        .never_says("installed");
    assert!(is_clean(&bench));
}

#[test]
fn only_a_runner_in_its_own_folder_counts() {
    let bench = bare();
    let other = format!(".local/share/arc/{VERSION}/arc{EXE_SUFFIX}");
    let other = common::put(&bench.far, &other, "#!/bin/sh\ntouch \"$HOME/ran\"\n");
    common::executable(&other);
    bench
        .arc(&["node", "refresh", "box"])
        .ok()
        .says(&format!("installed runner {VERSION} on box"));
    assert!(bench.runner().exists());
    assert!(!bench.far.join("ran").exists());
}

#[test]
fn several_calls_can_install_at_the_same_time() {
    let bench = bare();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| bench.arc(&["node", "refresh", "box"]).ok());
        }
    });
    assert!(is_clean(&bench));
}

#[test]
fn a_program_that_does_not_run_there_is_not_kept() {
    let bench = bare();
    let odd = common::put(&bench.near, "odd", "\x7fELF, but not really");
    let odd = odd.to_str().unwrap();
    bench
        .arc(&["node", "refresh", "box", "--runner-binary", odd])
        .failed(125)
        .says("cannot install the runner");
    assert!(!bench.runner().exists());
    assert!(is_clean(&bench));
}

fn release(folder: &Path, sum: Option<&str>) {
    let target = Platform::own().unwrap().target();
    let name = format!("arc-{VERSION}-{target}");
    let version = folder.join(format!("arc-v{VERSION}"));
    fs::create_dir_all(version.join(&name)).unwrap();
    fs::copy(
        env!("CARGO_BIN_EXE_arc"),
        version.join(&name).join(format!("arc{EXE_SUFFIX}")),
    )
    .unwrap();
    let archive = format!("{name}.tar.gz");
    let mut tar = Command::new("tar");
    tar.args(["-czf", &archive, &name]).current_dir(&version);
    finish(tar).ok();
    let sum = sum.map(str::to_owned).unwrap_or_else(|| {
        use sha2::{Digest, Sha256};
        let sum = Sha256::digest(fs::read(version.join(&archive)).unwrap());
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    });
    fs::write(version.join("SHA256SUMS"), format!("{sum}  {archive}\n")).unwrap();
}

#[test]
fn a_release_is_only_installed_with_the_right_sum() {
    let bench = bare();
    let refresh = |folder: &str| {
        let releases = bench.near.join(folder);
        let mut command = bench.command(&["node", "refresh", "box"]);
        command.env(
            "ARC_TEST_RELEASES",
            format!("file://{}", common::in_url(&releases)),
        );
        finish(command)
    };
    refresh("none")
        .failed(125)
        .says("cannot download")
        .says("--runner-binary");
    release(&bench.near.join("bad"), Some(&"0".repeat(64)));
    refresh("bad").failed(125).says("does not have the sum");
    assert!(!bench.runner().exists());
    release(&bench.near.join("good"), None);
    refresh("good").ok().says("installed runner");
}

#[test]
fn the_login_shell_can_be_another_one() {
    if cfg!(windows) {
        for shell in ["powershell", r"C:\Program Files\Git\bin\bash.exe"] {
            let bench = Bench::with(Setup {
                daemon: &format!("Shell {shell}"),
                is_bare: true,
                ..Setup::default()
            });
            let refresh = ["node", "refresh", "box"];
            bench.arc(&refresh).ok().says("installed");
            bench.arc(&["run", "-n", "box", "--", "true"]).ok();
        }
        return;
    }
    let shells = ["bash", "zsh", "fish", "dash"].map(|name| {
        let found = Command::new(name).args(["-c", "true"]).output();
        found.is_ok().then(|| common::find(name))
    });
    let shells: Vec<_> = shells.into_iter().flatten().collect();
    eprintln!("tried with {shells:?}");
    std::thread::scope(|scope| {
        for shell in shells {
            scope.spawn(move || try_shell(&shell));
        }
    });
}

fn try_shell(shell: &Path) {
    let shell = shell.to_str().unwrap();
    let bench = Bench::with(Setup {
        daemon: &format!(
            "ForceCommand echo noise; exec {shell} -c \"$SSH_ORIGINAL_COMMAND\"\nSetEnv \
             SHELL={shell} HOME=@FAR@"
        ),
        is_bare: true,
        ..Setup::default()
    });
    let noise = "echo noise\nexport FROM_RC=1\n";
    for file in [".profile", ".zprofile", ".zshenv"] {
        bench.put(file, noise);
    }
    bench.put(
        ".config/fish/config.fish",
        "echo noise\nset -gx FROM_RC 1\n",
    );
    bench
        .arc(&["node", "refresh", "box"])
        .ok()
        .says("installed");
    let read = bench.text(".local/state/arc/environment.json");
    assert!(read.contains("FROM_RC"), "{shell}: {read}");
}
