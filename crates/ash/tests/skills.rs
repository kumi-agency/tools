mod common;

use std::collections::BTreeSet;

use common::Workspace;

const COMMANDS: [&str; 14] = [
    "run", "again", "eval", "log", "start", "restart", "wait", "stop", "use", "status", "bind",
    "unbind", "end", "stats",
];

fn printed(args: &[&str]) -> String {
    let output = Workspace::new().run(args);
    assert_eq!(output.error, "", "{args:?}");
    assert_eq!(output.exit, 0, "{args:?}");
    output.out
}

fn skills() -> Vec<(String, String)> {
    let of_command = |command| (format!("ash-{command}"), printed(&["skills", command]));
    let mut skills = vec![("ash".to_owned(), printed(&["--help"]))];
    skills.extend(COMMANDS.map(of_command));
    skills
}

#[test]
fn every_skill_has_the_form_of_the_specification() {
    for (name, skill) in skills() {
        let rest = skill.strip_prefix("---\nname: ").unwrap();
        let (found, rest) = rest.split_once("\ndescription: ").unwrap();
        let (description, body) = rest.split_once("\n---\n\n# ").unwrap();
        assert_eq!(found, name);
        for part in ["\n", ": ", " #"] {
            assert!(!description.contains(part), "{name}: {part:?}");
        }
        assert!(description.starts_with(|first: char| first.is_ascii_uppercase()));
        assert!(description.ends_with('.'), "{name}");
        assert!(description.chars().count() <= 1024, "{name}");
        assert!(description.contains("Use it "), "{name}");

        assert!(body.starts_with(&name.replace('-', " ")), "{name}");
        assert!(!skill.contains('\r') && !skill.contains("{{"), "{name}");
        assert!(skill.ends_with('\n') && !skill.ends_with("\n\n"), "{name}");
        let limit = if name == "ash" { 4500 } else { 8000 };
        let length = skill.chars().count();
        assert!(length <= limit, "{name}: {length}");
    }
}

#[test]
fn the_skill_of_the_program_leads_to_the_others() {
    let skill = printed(&["--help"]);
    for part in ["`ash skills COMMAND`", "Exit codes: ", "`--max-chars N`"] {
        assert!(skill.contains(part), "{part}");
    }
    for command in COMMANDS {
        assert!(skill.contains(&format!("\nash {command} ")), "{command}");
    }
}

#[test]
fn the_three_tools_share_the_work() {
    let part = "\n## With the other two, if they are installed\n\n\
        - Read code and history with `ard`, change files with `aed`, build and test with `ash run`.\n\
        - Call `ard` and `aed` directly, not through `ash run`, and do not pipe a build or test into \
        `ard`: `ash` keeps the exit code and the whole log.\n\
        - After a change, test in the same call: `aed apply FILE <<'AED' && ash again`.\n\n";
    assert!(printed(&["--help"]).contains(part));
}

#[test]
fn all_ways_to_ask_for_help_print_the_same() {
    let whole = printed(&["--help"]);
    for args in [
        &["-h"][..],
        &["help"],
        &["skills"],
        &["skills", "ash"],
        &["skills", "skills"],
        &["skills", "--help"],
        &["--max-chars", "9", "--help"],
    ] {
        assert_eq!(printed(args), whole, "{args:?}");
    }
    for command in COMMANDS {
        let skill = printed(&["skills", command]);
        assert_ne!(skill, whole);
        for args in [[command, "--help"], [command, "-h"], ["help", command]] {
            assert_eq!(printed(&args), skill, "{args:?}");
        }
    }
    assert_eq!(
        printed(&["run", "-C", "a", "--help"]),
        printed(&["skills", "run"])
    );
    let none: [&str; 0] = [];
    let output = Workspace::new().run(&none);
    assert_eq!(
        (output.exit, output.out, output.error),
        (125, String::new(), whole)
    );
}

#[test]
fn the_help_of_another_program() {
    let workspace = Workspace::new();
    for args in [
        &["run", "-C", "a", "--", "cargo", "--help"][..],
        &["run", "-C", "a", "cargo", "--help"],
        &["run", "-C", "a", "cargo --help"],
    ] {
        let output = workspace.run(args);
        assert_eq!(output.exit, 0, "{args:?}: {output:?}");
        assert!(
            output.out.contains("Rust's package manager"),
            "{args:?}: {}",
            output.out
        );
    }
}

#[test]
fn a_skill_can_be_had_as_json() {
    let json = Workspace::new().run(&["skills", "log", "--json"]).json();
    assert_eq!(
        (&json["command"], &json["ok"]),
        (&"skills".into(), &true.into())
    );
    assert_eq!(json["data"]["topic"], "log");
    assert_eq!(json["data"]["text"], printed(&["skills", "log"]));
}

fn named_options<'a>(text: &'a str, command: &str) -> BTreeSet<&'a str> {
    let code = text.split('`').skip(1).step_by(2);
    let of_command = format!("ash {command} ");
    let ash = code.filter(|code| code.starts_with('-') || code.starts_with(&of_command));
    let own = ash.map(|code| code.split(" | ").next().unwrap());
    own.flat_map(str::split_whitespace)
        .filter(|word| word.starts_with('-') && !word.trim_start_matches('-').is_empty())
        .collect()
}

#[test]
fn every_option_is_listed_and_no_other_is_named() {
    let workspace = Workspace::new();
    for command in COMMANDS {
        let skill = printed(&["skills", command]);
        let blocks: Vec<&str> = skill.split("```").collect();
        let prose = blocks.into_iter().step_by(2).collect::<String>();
        let (prose, options) = prose.split_once("## Arguments and options").unwrap();
        let options = named_options(options, command);
        for option in ["--json", "--max-chars", "--session"] {
            assert!(options.contains(option), "{command}: {option}");
        }
        let unknown: Vec<_> = named_options(prose, command)
            .difference(&options)
            .copied()
            .collect();
        assert_eq!(unknown, [""; 0], "{command}");
        for option in options {
            let output = workspace.run(&[command, option]);
            assert!(
                !output.error.contains("unexpected argument"),
                "{}",
                output.error
            );
        }
    }
    let run = printed(&["skills", "run"]);
    for line in [
        "\n- `-C DIR`: ",
        "\n- `--timeout DURATION`: ",
        "\n- `-j N`: ",
    ] {
        assert!(run.contains(line), "{line}");
    }
}

fn examples(text: &str) -> Vec<String> {
    let blocks = text.split("```sh\n").skip(1);
    let lines = blocks.flat_map(|block| block.split("```").next().unwrap().lines());
    let is_command = |line: &&str| line.starts_with("ash ");
    lines.filter(is_command).map(str::to_owned).collect()
}

fn project() -> Workspace {
    let workspace = Workspace::new();
    for name in ["api", "web"] {
        std::fs::create_dir_all(workspace.path(&format!("{name}/src"))).unwrap();
        let manifest = format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n\n[workspace]\n");
        workspace.put(&format!("{name}/Cargo.toml"), &manifest);
        workspace.put(&format!("{name}/src/lib.rs"), "#[test]\nfn works() {}\n");
    }
    workspace.put(
        "Cargo.toml",
        "[package]\nname = \"all\"\nedition = \"2024\"\n\n[workspace]\n",
    );
    std::fs::create_dir(workspace.path("src")).unwrap();
    workspace.put("src/lib.rs", "");
    workspace.put("x.rs", "fn x() {}\n");
    workspace.put("script.js", "return 1");
    workspace.put(".env", "PORT=3000\n");
    let mut git = std::process::Command::new("git");
    git.args(["init", "-q"]).current_dir(&workspace.root);
    assert!(git.status().unwrap().success());
    let lines: String = (0..300).map(|n| format!("line {n}\n")).collect();
    let file = workspace.put("lines", lines);
    for name in ["api-build-7f3a", "api-srv"] {
        workspace.run(&["start", name, "--", "aid", "out", "done"]);
    }
    for _ in 2..12 {
        workspace.aid(&["print", &file]);
    }
    std::fs::create_dir_all(workspace.path("services/api/src")).unwrap();
    std::fs::create_dir(workspace.path("bin")).unwrap();
    #[cfg(windows)]
    workspace.put("bin/npm.cmd", "@aid http %5 200\r\n");
    #[cfg(unix)]
    {
        let npm = workspace.put("bin/npm", "#!/bin/sh\nexec aid http \"$5\" 200\n");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&npm, mode).unwrap();
    }
    workspace.run(&["bind", "web", "web"]);
    workspace
}

#[test]
fn every_example_works() {
    let readme =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let mut texts = skills();
    let parts = readme.split("\n## ");
    texts.extend(parts.map(|part| ("README.md".to_owned(), part.to_owned())));
    let ash = std::path::Path::new(env!("CARGO_BIN_EXE_ash"))
        .parent()
        .unwrap();
    let mut done = BTreeSet::new();
    let mut failed = Vec::new();
    for (name, text) in texts {
        let workspace = project();
        for example in examples(&text) {
            let is_for_sh = example.contains(" --shell 'for ");
            let example = match cfg!(windows) {
                true => example.replace("; exec sleep 600", " && aid sleep 60000"),
                false => example,
            };
            if example.contains("SKILL.md")
                || cfg!(windows) && is_for_sh
                || !done.insert(example.clone())
            {
                continue;
            }
            if let Some((name, _)) = example.split_once(" again ")
                && let Some(name) = name.strip_prefix("ash @")
            {
                let test = format!("@{name}");
                workspace.run(&[&test, "--", "cargo", "test", "--offline"]);
            }
            let mut command = std::process::Command::new("sh");
            let model = workspace.command::<&str>(&[]);
            command.arg("-c").arg(&example).current_dir(&workspace.root);
            for (name, value) in model.get_envs() {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            let bin = workspace.path("bin");
            let aid = common::aid().parent().unwrap();
            let path = std::env::var_os("PATH").unwrap();
            let own = [&bin, ash, aid].map(std::path::Path::to_owned);
            let path = own.into_iter().chain(std::env::split_paths(&path));
            command.env("PATH", std::env::join_paths(path).unwrap());
            let output = common::finish(command, "");
            if output.exit != 0 || !output.error.is_empty() {
                failed.push(format!("{name}: {example}: {output:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(done.len() >= 10, "{done:?}");
}

#[test]
fn every_script_works() {
    let skill = printed(&["skills", "eval"]);
    let heredoc = skill.split("ash eval - <<'EOF'\n").nth(1).unwrap();
    let heredoc = heredoc.split("EOF\n").next().unwrap();
    let readme = concat!(env!("CARGO_MANIFEST_DIR"), "/README.md");
    let readme = std::fs::read_to_string(readme).unwrap();
    let blocks = [&skill, &readme].map(|text| text.split("```js\n").skip(1).collect::<Vec<_>>());
    let blocks = blocks.concat().into_iter();
    let blocks = blocks.map(|block| block.split("```").next().unwrap());
    let scripts: Vec<&str> = [heredoc].into_iter().chain(blocks).collect();
    assert!(scripts.len() >= 3);
    for script in scripts {
        let workspace = project();
        let mut command = workspace.command(&["eval", "-"]);
        let path = command.get_envs().find(|(name, _)| *name == "PATH");
        let path = std::env::split_paths(path.unwrap().1.unwrap());
        let path = [workspace.path("bin")].into_iter().chain(path);
        let path = std::env::join_paths(path).unwrap();
        command.env("PATH", path);
        let output = common::finish(command, script);
        assert_eq!(output.exit, 0, "{script}: {output:?}");
        assert!(output.out.len() > 2, "{script}: {output:?}");
    }
}

#[test]
fn a_command_that_does_not_exist_says_what_to_use() {
    let workspace = Workspace::new();
    for (args, expected) in [
        (&["cd", "a"][..], "use: ash use a\n"),
        (&["enter", "a"], "use: ash use a\n"),
        (&["entry", "a"], "use: ash use a\n"),
        (&["exit"], "use: ash end\n"),
        (&["quit"], "use: ash end\n"),
        (&["close"], "use: ash end\n"),
        (&["clean"], "use: ash end\n"),
        (&["list"], "use: ash status\n"),
        (&["ls"], "use: ash status\n"),
        (&["ps"], "use: ash status\n"),
        (&["jobs"], "use: ash status\n"),
        (&["logs", "3"], "use: ash log 3\n"),
        (&["tail", "3"], "use: ash log 3\n"),
        (&["kill", "3"], "use: ash stop 3\n"),
        (
            &["exec", "-C", "a", "--", "aid", "touch", "ran"],
            "use: ash run -C a -- aid touch ran\n",
        ),
        (&["bg", "aid"], "use: ash start NAME -- aid\n"),
        (&["rerun", "3"], "use: ash again 3\n"),
        (&["daemon", "start", "x"], "use: ash start x\n"),
        (&["daemon", "logs", "3"], "use: ash log 3\n"),
        (&["daemon", "wait", "x"], "use: ash wait x\n"),
        (&["daemon", "status"], "use: ash status\n"),
        (&["daemon", "stop"], "use: ash stop\n"),
        (&["sessions", "new"], "sessions start by themselves"),
        (&["new"], "sessions start by themselves"),
        (
            &["aid", "touch", "ran"],
            "to run a program: ash run -- aid touch ran\n",
        ),
        (&["rnu", "--", "aid"], "did you mean 'ash run'?"),
        (&["skills", "rnu"], "did you mean 'ash skills run'?"),
        (
            &["skills", "xyz"],
            "there are skills for run, again, eval, log, ",
        ),
        (
            &["-c", "aid touch ran"],
            "it is not the Almquist shell\nuse: ash run --shell ",
        ),
        (
            &["script.sh", "x"],
            "it is not the Almquist shell\nuse: ash run -- sh script.sh x\n",
        ),
    ] {
        let output = workspace.run(args);
        assert_eq!((output.exit, &*output.out), (125, ""), "{args:?}");
        assert!(
            output.error.contains(expected),
            "{args:?}: {}",
            output.error
        );
        assert!(!workspace.path("ran").exists() && !workspace.path("a/ran").exists());
    }
    if cfg!(unix) {
        let output = workspace.run(&["ls", "-la"]);
        assert!(
            output
                .error
                .ends_with("to run the program ls: ash run -- ls -la\n")
        );
    }
}
