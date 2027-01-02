mod common;

use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use common::{Bench, finish};

const COMMANDS: [&str; 10] = [
    "run", "start", "wait", "log", "stop", "status", "push", "pull", "forward", "node",
];

fn call(args: &[&str]) -> common::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_arc"));
    let home = std::env::temp_dir().join(format!("arc-skills-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    command
        .args(args)
        .env("HOME", &home)
        .env("USERPROFILE", &home);
    finish(command)
}

fn printed(args: &[&str]) -> String {
    let output = call(args).ok();
    assert_eq!(output.error, "", "{args:?}");
    output.out
}

fn skills() -> Vec<(String, String)> {
    let of_command = |command| (format!("arc-{command}"), printed(&["skills", command]));
    let mut skills = vec![("arc".to_owned(), printed(&["--help"]))];
    skills.extend(COMMANDS.map(of_command));
    skills.push(("arc: what".to_owned(), printed(&["skills", "rules"])));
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
        let limit = if name == "arc" { 2500 } else { 8000 };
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
    assert!(guide.contains("\n`arc` "), "{guide}");
    assert!(guide.contains("`TOOL COMMAND --help`"), "{guide}");
}

#[test]
fn the_skill_of_the_program_leads_to_the_others() {
    let whole = printed(&["--help"]);
    for command in COMMANDS {
        assert!(whole.contains(&format!("\narc {command} ")), "{command}");
        let skill = printed(&["skills", command]);
        for args in [[command, "--help"], [command, "-h"], ["help", command]] {
            assert_eq!(printed(&args), skill, "{args:?}");
        }
    }
    for args in [&["-h"][..], &["help"], &["skills"], &["skills", "arc"]] {
        assert_eq!(printed(args), whole, "{args:?}");
    }
    let others = "\n## With the other tools, if they are installed\n";
    assert!(printed(&["skills", "rules"]).contains(others));
    let nothing = call(&[]).failed(125);
    assert_eq!((nothing.out, nothing.error), (String::new(), whole));
    call(&["skills", "rnu"])
        .failed(125)
        .says("did you mean 'arc skills run'?");
    let json = call(&["skills", "log", "--json"]).ok().json();
    assert_eq!(json["data"]["text"], printed(&["skills", "log"]));
}

fn named_options<'a>(text: &'a str, command: &str) -> BTreeSet<&'a str> {
    let code = text.split('`').skip(1).step_by(2);
    let of_command = format!("arc {command} ");
    let own = code.filter(|code| code.starts_with('-') || code.starts_with(&of_command));
    own.flat_map(str::split_whitespace)
        .filter(|word| word.starts_with('-') && !word.trim_start_matches('-').is_empty())
        .map(|word| word.trim_end_matches(']'))
        .collect()
}

#[test]
fn every_option_is_listed_and_no_other_is_named() {
    for command in COMMANDS {
        let skill = printed(&["skills", command]);
        let blocks: Vec<&str> = skill.split("```").collect();
        let prose = blocks.into_iter().step_by(2).collect::<String>();
        let (prose, options) = prose.split_once("## Arguments and options").unwrap();
        let options = named_options(options, command);
        for option in ["--json", "--max-chars", "--session"] {
            assert!(options.contains(option), "{command}: {option}");
        }
        let named = named_options(prose, command);
        let unknown: Vec<_> = named.difference(&options).copied().collect();
        let others = ["-C", "-L", "--env-file", "--env"];
        let unknown: Vec<_> = unknown.iter().filter(|it| !others.contains(it)).collect();
        assert!(unknown.is_empty(), "{command}: {unknown:?}");
    }
}

fn examples(text: &str) -> Vec<String> {
    let blocks = text.split("```sh\n").skip(1);
    let lines = blocks.flat_map(|block| block.split("```").next().unwrap().lines());
    let is_command = |line: &&str| line.starts_with("arc ");
    lines.filter(is_command).map(str::to_owned).collect()
}

fn project() -> Bench {
    let bench = Bench::new();
    let program = |name: &str, text: &str| {
        let text = format!("#!/bin/sh\n{text}\n");
        common::program(&bench.far.join("bin"), name, &text);
    };
    program(
        "cargo",
        "mkdir -p target/release; echo x > target/release/app",
    );
    if cfg!(windows) {
        program("uptime", "echo up");
    }
    let server = bench.put("server.py", common::SERVER);
    let server = format!("exec python3 '{}' 3000 200", server.display());
    program("npm", &server);
    let path = format!(
        "PATH={}:$PATH\nexport PATH\n",
        bench.far.join("bin").display()
    );
    for file in [".profile", ".zprofile"] {
        bench.put(file, &path);
    }
    bench.put("api/x.rs", "");
    bench.put("x.rs", "");
    bench.put("api/out", "");
    bench.put("api/target/release/app", "");
    bench.put("api/reports/a", "");
    bench.put("web/reports/a", "");
    bench.put("app/report.json", "{}");
    let nodes = bench.near.join(".config/arc/nodes.toml");
    let own = fs::read_to_string(&nodes).unwrap();
    let as_node = |name: &str| own.replace("nodes.box", &format!("nodes.{name}"));
    let tags = "tags = [\"gpu\", \"lab\"]\n";
    fs::write(&nodes, as_node("linux") + &as_node("gpu") + tags).unwrap();

    let many = "for i in $(seq 300); do echo line $i; done";
    let near = |name: &str, text: &str| common::put(&bench.near, name, text);
    near("app.toml", "a = 1\n");
    near("report.json", "{}\n");
    near("dist/config.json", "{}\n");
    near(".gitignore", "dist\n.*\nbin\nown\n");
    near("fix.sh", "echo fixed\n");
    near("train.sh", "sleep 1\n");
    let web = near("project/web/docs/b", "b");
    let web = web.ancestors().nth(2).unwrap();
    let slots = serde_json::json!([{ "name": "web", "dir": web }]);
    let answer = serde_json::json!({ "data": { "session": "test", "slots": slots } });
    let ash =
        format!("#!/bin/sh\ncase $1 in --version) echo ash 0.1.0;; *) echo '{answer}';; esac\n");
    common::program(&bench.near.join("bin"), "ash", &ash);
    bench.arc(&["start", "linux:api-srv", "--shell", many]).ok();
    bench.arc(&["start", "gpu:train", "--", "true"]).ok();
    for _ in 0..10 {
        bench.arc(&["run", "-n", "linux", "--shell", many]).ok();
    }
    bench
}

#[test]
fn every_example_works() {
    let readme = concat!(env!("CARGO_MANIFEST_DIR"), "/README.md");
    let readme = fs::read_to_string(readme).unwrap();
    let mut texts = skills();
    let parts = readme.split("\n## ");
    texts.extend(parts.map(|part| ("README.md".to_owned(), part.to_owned())));
    let guide = include_str!("../../ard/src/guide/arc.md");
    let guide = guide.replace("NODE", "linux").replace("DIR", "app");
    texts.push(("guide".to_owned(), guide));
    let mut done = BTreeSet::new();
    let mut failed = Vec::new();
    for (name, text) in texts {
        let mut examples = examples(&text);
        examples.retain(|example| {
            let is_other = |part: &str| example.contains(part);
            !["10.0.0.7", " win", "SKILL.md", "--request", "PATTERN"]
                .iter()
                .any(|it| is_other(it))
                && done.insert(example.clone())
        });
        if examples.is_empty() {
            continue;
        }
        let bench = project();
        for example in examples {
            let mut command = Command::new("sh");
            command.arg("-c").arg(&example);
            command.current_dir(&bench.near);
            let model = bench.command::<&str>(&[]);
            for (name, value) in model.get_envs() {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            let own = bench.near.join("own");
            fs::create_dir_all(&own).unwrap();
            let arc = own.join(format!("arc{}", std::env::consts::EXE_SUFFIX));
            if !arc.exists() {
                common::link(std::path::Path::new(env!("CARGO_BIN_EXE_arc")), &arc);
            }
            let path = model.get_envs().find(|(name, _)| *name == "PATH");
            let path = path.unwrap().1.unwrap().to_str().unwrap().to_owned();
            let path = std::iter::once(own).chain(std::env::split_paths(&path));
            command.env("PATH", std::env::join_paths(path).unwrap());
            command.stdin(std::process::Stdio::null());
            let output = finish(command);
            let is_known = example.starts_with("arc node add gpu") && output.exit == 125;
            if output.exit != 0 && !is_known {
                failed.push(format!("{name}: {example}: {output:?}"));
            }
        }
        bench.arc(&["forward", "--stop", "--all"]).ok();
        bench.arc(&["stop", "linux", "--all"]);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(done.len() >= 40, "{done:?}");
}
