mod common;

use std::io::{Write, pipe};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use common::{Output, Workspace, finish};

#[cfg(unix)]
const LEFT_OUT: &str = "[ash] the input of what is around this call, such as a loop, was left \
                        alone; --stdin passes it on\n";
const LATE: &str = "an input came only after the start";

fn shells() -> Vec<PathBuf> {
    if cfg!(windows) {
        let git = PathBuf::from(env::var_os("ProgramFiles").unwrap()).join("Git");
        return vec![git.join(r"bin\bash.exe"), git.join(r"usr\bin\bash.exe")];
    }
    let path = env::var_os("PATH").unwrap();
    let find = |name: &str| {
        let mut found = env::split_paths(&path).map(|folder| folder.join(name));
        found.find(|file| file.is_file())
    };
    let shells: Vec<_> = ["bash", "sh", "zsh"].into_iter().filter_map(find).collect();
    assert!(shells.len() == 3 || env::var_os("CI").is_none());
    shells
}

fn in_shell(workspace: &Workspace, shell: &PathBuf, script: &str) -> Command {
    let mut command = prepared(workspace, shell);
    command.arg("-c").arg(script);
    command
}

fn prepared(workspace: &Workspace, shell: &PathBuf) -> Command {
    let prepared = workspace.command::<&str>(&[]);
    let mut command = Command::new(shell);
    command.current_dir(&workspace.root);
    for (name, value) in prepared.get_envs() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let ash = env!("CARGO_BIN_EXE_ash").replace('\\', "/");
    command.env("ASH", ash).stdin(Stdio::null());
    command
}

#[test]
fn what_a_shell_gives_to_ash_reaches_the_command() {
    let workspace = Workspace::new();
    workspace.put("file", "one\n");
    workspace.run(&["bind", "a", "a"]);
    for shell in shells() {
        for script in [
            "\"$ASH\" run -- aid upper <<'EOF'\none\nEOF",
            "\"$ASH\" @a -- aid upper <<'EOF' && true\none\nEOF",
            "true; \"$ASH\" @a -- aid upper <<'EOF'\none\nEOF\ntrue",
            "\"$ASH\" run 'aid out x && aid upper | aid cat' <<'EOF' | grep -v x\none\nEOF",
            "\"$ASH\" run --shell 'aid upper' < file",
            "echo one | \"$ASH\" run -- aid upper",
            "(sleep 0.5; echo one) | \"$ASH\" run -- aid upper",
            "echo one | (cd .; cat) | \"$ASH\" @a aid upper; true",
            "\"$ASH\" run --stdin -- aid upper < file",
        ] {
            let output = finish(in_shell(&workspace, &shell, script), "");
            let name = shell.display();
            assert_eq!(
                (output.exit, &*output.body()),
                (0, "ONE\n"),
                "{name}: {script}: {output:?}"
            );
        }
        let long = "\"$ASH\" run -- aid seq 1 200000 --raw | \"$ASH\" run -- aid count";
        let output = finish(in_shell(&workspace, &shell, long), "");
        assert_eq!(output.exit, 0, "{output:?}");
        let flood = "aid flood | \"$ASH\" run -- aid head; true";
        let output = finish(in_shell(&workspace, &shell, flood), "");
        assert_eq!((output.exit, &*output.body()), (0, "y\n"), "{output:?}");
    }
}

#[test]
fn an_idle_pipe_is_no_input() {
    let workspace = Workspace::new();
    let (reader, writer) = pipe().unwrap();
    let start = Instant::now();
    for shell in shells() {
        for script in [
            "\"$ASH\" run -- aid cat",
            "true; \"$ASH\" run -- aid cat; exit $?",
        ] {
            let mut command = in_shell(&workspace, &shell, script);
            command.stdin(reader.try_clone().unwrap());
            let output = finish(command, "");
            assert_eq!((output.exit, &*output.body()), (0, ""), "{output:?}");
            assert!(!output.out.contains("[ash]"), "{output:?}");
        }
    }
    assert!(start.elapsed() < Duration::from_secs(15));
    drop(writer);
}

#[cfg(unix)]
#[test]
fn an_idle_pipe_is_no_input_if_something_else_is_put_aside() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};

    let workspace = Workspace::new();
    let (reader, writer) = pipe().unwrap();
    for shell in shells() {
        for script in [
            "{ \"$ASH\" run -- sh; } 2>/dev/null; exit $?",
            "f() { \"$ASH\" run -- aid cat; }; f 2>/dev/null; exit $?",
        ] {
            let (stderr, _other) = UnixStream::pair().unwrap();
            let mut command = in_shell(&workspace, &shell, script);
            command.stdin(reader.try_clone().unwrap());
            command.stderr(OwnedFd::from(stderr));
            let start = Instant::now();
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(start.elapsed() < Duration::from_secs(5), "{output:?}");
        }
        let slow = "(sleep 0.5; echo aid out x) | { \"$ASH\" run -- sh; }";
        let output = finish(in_shell(&workspace, &shell, slow), "");
        assert_eq!((output.exit, &*output.body()), (0, "x\n"), "{output:?}");
    }
    drop(writer);
}

#[test]
fn an_input_that_comes_too_late_is_mentioned() {
    let workspace = Workspace::new();
    let (reader, mut writer) = pipe().unwrap();
    let mut command = workspace.command(&["run", "aid note started x && aid sleep 1500"]);
    command.stdin(reader);
    let path = workspace.path("started");
    let late = thread::spawn(move || {
        while !path.exists() {
            thread::sleep(Duration::from_millis(5));
        }
        writer.write_all(b"late\n").unwrap();
        writer
    });
    let output = finish(command, "");
    late.join().unwrap();
    assert_eq!(output.exit, 0, "{output:?}");
    assert!(output.out.contains(LATE), "{output:?}");
}

#[cfg(unix)]
#[test]
fn an_input_of_something_around_the_call_is_left_alone() {
    let workspace = Workspace::new();
    workspace.put("list", "one\ntwo\n");
    let run = |shell: &PathBuf, script: &str| finish(in_shell(&workspace, shell, script), "");
    for shell in &shells() {
        let output = run(
            shell,
            "while read x; do \"$ASH\" run -- aid out $x; done < list",
        );
        assert_eq!(output.body(), "one\ntwo\n", "{output:?}");
        if shell.ends_with("bash") {
            assert_eq!(output.out.matches(LEFT_OUT).count(), 1, "{output:?}");
        }
        for script in [
            "{ \"$ASH\" run -- sh; } <<'EOF'\naid out x\nEOF",
            "f() { \"$ASH\" run 'sh -s - a'; }; echo aid out x | f",
            "echo aid out x | (cd .; \"$ASH\" run -- sh; exit $?)",
            "{ \"$ASH\" run --stdin -- sh; } <<'EOF'\naid out x\nEOF",
        ] {
            let output = run(shell, script);
            let result = (output.exit, &*output.body());
            assert_eq!(result, (0, "x\n"), "{script}: {output:?}");
        }
        let output = run(shell, "{ \"$ASH\" run -- sh < /dev/null; } < list");
        assert_eq!((output.exit, &*output.body()), (0, ""), "{output:?}");
    }
}

#[cfg(unix)]
#[test]
fn what_the_shell_reads_its_commands_from_stays_there() {
    let workspace = Workspace::new();
    let commands = "\"$ASH\" run -- sh; echo \"= $?\"\n\"$ASH\" run -- aid cat\nexit 3\n";
    for shell in shells().iter().filter(|shell| shell.ends_with("bash")) {
        let output = finish(prepared(&workspace, shell), commands);
        assert_eq!((output.exit, &*output.body()), (3, "= 125\n"), "{output:?}");
        assert!(
            output.error.contains("its shell reads commands"),
            "{output:?}"
        );
        assert!(!output.out.contains("[ash]"), "{output:?}");
    }
}

#[test]
fn several_directories_cannot_have_one_input() {
    let workspace = Workspace::new();
    workspace.run(&["bind", "a", "a"]);
    workspace.run(&["bind", "b", "b"]);
    let args = ["run", "-C", "a", "-C", "b", "--", "aid", "cat"];
    for args in [&args[..], &["@all", "--", "aid", "cat"]] {
        let output = finish(workspace.command(args), "x\n");
        assert_eq!(output.exit, 125, "{output:?}");
        assert!(output.error.contains("here are 2"), "{output:?}");
        assert_eq!(workspace.run(args).exit, 0);
        let mut command = workspace.command(args);
        let file = workspace.put("empty", "");
        command.stdin(fs::File::open(file).unwrap());
        assert_eq!(finish(command, "").exit, 0);
    }
}

#[test]
fn a_command_keeps_its_input_in_the_background() {
    let workspace = Workspace::new();
    let args = ["run", "--detach-after", "200ms", "aid sleep 800 && aid cat"];
    let file = workspace.put("file", "text\n");
    let given = |from: &str| -> Output {
        let mut command = workspace.command(&args);
        if from == "file" {
            command.stdin(fs::File::open(&file).unwrap());
            return finish(command, "");
        }
        finish(command, "text\n")
    };
    for from in ["file", "pipe"] {
        let output = given(from);
        assert_eq!(output.exit, 75, "{output:?}");
        let job = output.out.split("-> job: ").nth(1).unwrap();
        let job = job.split(' ').next().unwrap().to_owned();
        let output = workspace.run(&["wait", &job]);
        assert_eq!((output.exit, &*output.body()), (0, "text\n"), "{output:?}");
    }
}

#[test]
fn a_job_and_a_repeated_run_take_it_too() {
    let workspace = Workspace::new();
    let start = ["start", "srv", "aid upper && aid sleep 60000"];
    let args = [&start[..2], &["--wait-pattern", "ONE"], &start[2..]].concat();
    let output = finish(workspace.command(&args), "one\n");
    assert!(output.out.contains("\nONE\n"), "{output:?}");
    let output = workspace.run(&["restart", "srv"]);
    assert_eq!(output.exit, 125, "{output:?}");
    assert_eq!(workspace.run(&["stop", "srv"]).exit, 0);

    let run = ["run", "--", "aid", "upper"];
    assert_eq!(finish(workspace.command(&run), "two\n").body(), "TWO\n");
    let output = workspace.run(&["again", "2"]);
    assert_eq!(output.exit, 125, "{output:?}");
    assert!(output.error.contains("ash again 2 < FILE"), "{output:?}");
    let output = finish(workspace.command(&["again", "2"]), "three\n");
    assert_eq!((output.exit, &*output.body()), (0, "THREE\n"), "{output:?}");
}

#[test]
fn a_script_of_eval_can_come_without_a_sign() {
    let workspace = Workspace::new();
    let output = finish(workspace.command(&["eval"]), "return 1 + 2");
    assert_eq!((output.exit, &*output.out), (0, "3\n"), "{output:?}");
    let output = finish(workspace.command(&["eval", "return 1"]), "x\n");
    assert_eq!(output.exit, 125, "{output:?}");
    assert!(
        output.error.contains("nothing reads the input"),
        "{output:?}"
    );
    assert_eq!(workspace.run(&["eval", "return 1"]).exit, 0);
    assert_eq!(workspace.run(&["eval"]).exit, 125);
}
