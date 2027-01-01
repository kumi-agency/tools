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
    skills.push(("ash: what".to_owned(), printed(&["skills", "rules"])));
    skills.push(("ash: code".to_owned(), printed(&["skills", "code"])));
    skills
}

#[test]
fn every_text_has_its_form() {
    for (name, skill) in skills() {
        assert!(
            skill.starts_with(&format!("# {}", name.replace('-', " "))),
            "{name}"
        );
        assert!(!skill.contains('\r') && !skill.contains("{{"), "{name}");
        assert!(skill.ends_with('\n') && !skill.ends_with("\n\n"), "{name}");
        let limit = if name == "ash" { 2500 } else { 9000 };
        let length = skill.chars().count();
        assert!(length <= limit, "{name}: {length}");
    }
}

#[test]
fn one_guide_leads_to_all_tools() {
    let guide = printed(&["skills", "guide"]);
    assert!(
        guide.starts_with("---\nname: agent-tools\ndescription: "),
        "{guide}"
    );
    assert!(guide.contains("\n`ash` "), "{guide}");
    assert!(guide.contains("`TOOL COMMAND --help`"), "{guide}");
}

#[test]
fn the_skill_of_the_program_leads_to_the_others() {
    let skill = printed(&["--help"]);
    for part in ["`ash skills COMMAND`", "`ash skills rules`", "Exit code 75"] {
        assert!(skill.contains(part), "{part}");
    }
    for command in COMMANDS {
        assert!(skill.contains(&format!("\nash {command} ")), "{command}");
    }
}

#[test]
fn all_tools_share_the_text_about_their_work() {
    let part = include_str!("../../ard/src/guide/together.md");
    let workspace = Workspace::new();
    for tool in [env!("CARGO_BIN_EXE_ash"), "ard", "aed"] {
        let mut command = std::process::Command::new(tool);
        command
            .args(["skills", "rules"])
            .current_dir(&workspace.root);
        let rules = common::finish(command, "").out.replace('\r', "");
        assert!(rules.contains(&part.replace('\r', "")), "{tool}: {rules}");
    }
    let rules = printed(&["skills", "rules"]);
    for part in ["Exit codes: ", "`--max-chars N`"] {
        assert!(rules.contains(part), "{part}");
    }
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

#[cfg(unix)]
fn two_repositories(workspace: &Workspace) {
    let many = "    # more\n".repeat(50);
    let a = format!("def old_name():\n    return 'old'\n\n\ndef long():\n{many}    return 1\n");
    let file = |name: &str, text: &str| {
        let path = workspace.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    file(
        "app/a.py",
        &a.replace("'old'", "'old text'").replace("old_name", "name"),
    );
    file("app/b.py", "a line\n\n\ndef test_x():\n    assert name()\n");
    file("app/src/a.py", &a);
    file("lib/a.py", &a);
    file("lib/src/d.py", "old_name = 1\n");
    for name in ["api", "web", "packages/api", "packages/web"] {
        file(&format!("app/{name}/a.txt"), "one\n");
    }
    for name in ["app", "lib"] {
        let more = ["commit --allow-empty -qm More"; 3];
        for args in ["init -q", "add .", "commit -qm Start"]
            .into_iter()
            .chain(more)
        {
            let mut git = std::process::Command::new("git");
            git.args(["-c", "user.name=a", "-c", "user.email=a@example.com"]);
            git.args(args.split(' ')).current_dir(workspace.path(name));
            assert!(git.status().unwrap().success());
        }
    }
    let fake = ["cargo", "make", "pytest"].map(|name| (name, "echo 1 passed"));
    for (name, act) in fake.into_iter().chain([("npm", "exec aid http 38479 200")]) {
        workspace.put(&format!("bin/{name}"), format!("#!/bin/sh\n{act}\n"));
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(workspace.path(&format!("bin/{name}")), mode).unwrap();
    }
}

#[cfg(unix)]
fn scripts_of_the_guide() -> Vec<String> {
    let guide = [
        include_str!("../../ard/src/guide/ard.md"),
        include_str!("../../ard/src/guide/aed.md"),
        include_str!("../../ard/src/guide/ash.md"),
    ];
    let guide = guide.concat();
    let prose = guide.split("```").step_by(2).collect::<String>();
    let inline = prose.split('`').skip(1).step_by(2);
    let mut scripts: Vec<String> = inline
        .filter(|code| code.starts_with("ash ") && *code != "ash eval")
        .map(str::to_owned)
        .collect();
    let blocks = guide.split("```sh\n").skip(1);
    for block in blocks.map(|block| block.split("```").next().unwrap()) {
        let starts = |line: &str| {
            ["ard ", "aed ", "ash "]
                .iter()
                .any(|it| line.starts_with(it))
        };
        let in_comment = block.lines().filter_map(|line| {
            let (_, comment) = line.split_once("  # ")?;
            let (_, command) = comment.split_once(": ")?;
            starts(command).then(|| command.to_owned())
        });
        scripts.extend(in_comment);
        for line in block.lines() {
            let line = line.split("  # ").next().unwrap().trim_end();
            match scripts.last_mut().filter(|_| !starts(line)) {
                Some(script) => {
                    script.push('\n');
                    script.push_str(line);
                }
                None => scripts.push(line.to_owned()),
            }
        }
    }
    let with = [
        ("NAME", "name"),
        ("[FILE]", "a.py"),
        ("CMD", "pytest"),
        ("--wait-port 3000", "--wait-port 38479"),
        ("'old' 'new'", "'old text' 'new'"),
        ("'OLD' 'NEW'", "'> 80' '>= 0'"),
    ];
    let filled = |script: String| {
        let mut script = script.replace("…", "a.py");
        with.iter()
            .for_each(|(mark, text)| script = script.replace(mark, text));
        match script.ends_with("<<'AED' && ash again") {
            true => script + "\n@@ append\n# The end.\nAED",
            false => script,
        }
    };
    scripts.into_iter().map(filled).collect()
}

#[cfg(unix)]
#[test]
fn every_example_of_the_guide_works() {
    let workspace = project();
    two_repositories(&workspace);
    workspace.run(&["bind", "lib", "lib"]);
    let bin = workspace.path("bin");
    let run = |script: &str| {
        let mut command = std::process::Command::new("sh");
        command.args(["-e", "-c", script]);
        for (name, value) in workspace.command::<&str>(&[]).get_envs() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let path = std::env::var_os("PATH").unwrap();
        let ash = std::path::Path::new(env!("CARGO_BIN_EXE_ash")).parent();
        let own = [&*bin, ash.unwrap(), common::aid().parent().unwrap()];
        let own = own.map(std::path::Path::to_owned).into_iter();
        let path = std::env::join_paths(own.chain(std::env::split_paths(&path)));
        command.env("PATH", path.unwrap());
        command.current_dir(workspace.path("app"));
        common::finish(command, "")
    };
    run("ash run -- cargo test");
    let mut scripts = scripts_of_the_guide();
    scripts.sort_by_key(|script| script.starts_with("ash @lib"));
    for script in &scripts {
        let output = run(script);
        assert_eq!(output.exit, 0, "{script}: {output:?}");
        if !script.contains("--fix") {
            assert_eq!(output.error, "", "{script}");
        }
        assert_ne!(output.out, "", "{script}");
        let output = run("git checkout -q . && git -C ../lib checkout -q .");
        assert_eq!(output.exit, 0, "{output:?}");
    }
    assert!(scripts.len() >= 17, "{scripts:#?}");
}

#[test]
fn every_script_works() {
    let skill = printed(&["skills", "eval"]) + &printed(&["skills", "code"]);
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
        (&["handover"], "own now, aho\nuse: aho\n"),
        (&["handover", "docs"], "use: aho add next docs\n"),
        (&["handover", "-"], "use: aho add next -\n"),
        (&["handover", ""], "use: aho done ID\n"),
        (
            &["handover", "--hook"],
            "out of the settings of Claude Code\n",
        ),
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
            "there are skills for run, again, eval, code, log, ",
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
