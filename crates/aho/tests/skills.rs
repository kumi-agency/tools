mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use common::repo::Repo;
use common::{aho, directory, finish, isolate, json_error, text};

const COMMANDS: [&str; 5] = ["add", "done", "rm", "notes", "show"];

fn printed(args: &[&str]) -> String {
    common::printed(&aho(args).output().unwrap(), args)
}

fn skills() -> Vec<(String, String)> {
    let of_command = |command| (format!("aho-{command}"), printed(&["skills", command]));
    let mut skills = vec![("aho".to_owned(), printed(&["--help"]))];
    skills.extend(COMMANDS.map(of_command));
    skills.push(("aho: what".to_owned(), printed(&["skills", "rules"])));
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
        let limit = if name == "aho" { 2500 } else { 8000 };
        let length = skill.chars().count();
        assert!(length <= limit, "{name}: {length}");
    }
}

#[test]
fn the_skill_of_the_program_leads_to_the_others() {
    let skill = printed(&["--help"]);
    for command in COMMANDS {
        assert!(skill.contains(&format!("\naho {command}")), "{command}");
    }
    let rules = printed(&["skills", "rules"]);
    for part in ["Exit codes: 0", "`~/.local/state/ard/notes`", "30 days"] {
        assert!(rules.contains(part), "{part}");
    }
    let guide = printed(&["skills", "guide"]);
    assert!(guide.starts_with("---\nname: agent-tools\n"), "{guide}");
    assert!(guide.contains("\n`aho` "), "{guide}");
}

#[test]
fn all_ways_to_ask_for_help_print_the_same() {
    let whole = printed(&["--help"]);
    for args in [&["-h"][..], &["help"], &["skills"], &["skills", "aho"]] {
        assert_eq!(printed(args), whole, "{args:?}");
    }
    for command in COMMANDS {
        let skill = printed(&["skills", command]);
        assert_ne!(skill, whole);
        for args in [[command, "--help"], [command, "-h"], ["help", command]] {
            assert_eq!(printed(&args), skill, "{args:?}");
        }
    }
    let json = printed(&["skills", "add", "--json"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["data"]["text"], printed(&["skills", "add"]));
    let output = aho(&["skills", "ad", "--json"]).output().unwrap();
    let json = json_error(&output, "usage");
    let message = json["error"]["message"].as_str().unwrap();
    assert!(message.contains("did you mean 'aho skills add'?"));
}

fn named_options(text: &str) -> BTreeSet<&str> {
    let code = text.split('`').skip(1).step_by(2);
    code.flat_map(str::split_whitespace)
        .filter(|word| word.starts_with('-') && !word.trim_start_matches('-').is_empty())
        .filter(|word| word.trim_start_matches('-') != "help")
        .collect()
}

#[test]
fn every_option_is_listed_and_no_other_is_named() {
    let all: BTreeSet<String> = COMMANDS
        .iter()
        .flat_map(|command| {
            let skill = printed(&["skills", command]);
            let (_, options) = skill.split_once("## Arguments and options").unwrap();
            let options = named_options(options);
            for option in ["--json", "--max-chars", "--session"] {
                assert!(options.contains(option), "{command}: {option}");
            }
            options.into_iter().map(str::to_owned).collect::<Vec<_>>()
        })
        .chain(["-C", "-n", "--stat"].map(str::to_owned))
        .collect();
    for (name, skill) in skills() {
        let prose: String = skill.split("```").step_by(2).collect();
        let unknown: Vec<&str> = named_options(&prose)
            .into_iter()
            .filter(|option| !all.contains(*option))
            .collect();
        assert_eq!(unknown, [""; 0], "{name}");
    }
}

fn examples(skill: &str, language: &str) -> Vec<String> {
    let start = format!("```{language}\n");
    let blocks = skill.split(&start).skip(1);
    let blocks = blocks.map(|block| block.split("```").next().unwrap().to_owned());
    blocks.collect()
}

#[test]
fn every_example_works() {
    let repo = Repo::git("skills/project");
    repo.write(
        "src/a.rs",
        "fn open_file() {}\n".to_owned() + &"// a line\n".repeat(99),
    );
    repo.write("README.md", "# Project\n\n## Installing\n\nCopy it.\n");
    let program = Path::new(env!("CARGO_BIN_EXE_aho")).parent().unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let path = [program.to_owned()]
        .into_iter()
        .chain(std::env::split_paths(&path));
    let path = std::env::join_paths(path).unwrap();
    let mut count = 0;
    for (name, skill) in skills() {
        let state = directory("skills_state");
        let run = |line: &str| {
            let bash = match cfg!(windows) {
                true => r"C:\Program Files\Git\bin\bash.exe",
                false => "bash",
            };
            let mut command = Command::new(bash);
            command.arg("-s");
            isolate(&mut command);
            repo.isolate(&mut command);
            command
                .current_dir(&repo.root)
                .env("PATH", &path)
                .env("ASH_SESSION", "one")
                .env("ARD_STATE_DIR", state.join("ard"))
                .env("AHO_STATE_DIR", state.join("aho"));
            for name in ["TMPDIR", "TMP", "TEMP"] {
                command.env(name, &state);
            }
            let output = finish(command, line);
            let errors = String::from_utf8_lossy(&output.stderr);
            assert_eq!(errors, "", "{name}: {line}");
            assert!(output.status.success(), "{name}: {line}");
            assert_ne!(text(&output.stdout), "", "{name}: {line}");
        };
        if skill.contains("--run 12") {
            run("for n in 1 2 3 4 5 6 7 8 9 10 11 12; do ash run 'aid cat < README.md'; done");
        }
        for block in examples(&skill, "sh") {
            if ["aho-done", "aho-rm", "aho-notes", "aho-show"].contains(&&*name) {
                run("aho add next a; aho add rule b; aho add note src/a.rs open_file c");
            }
            for line in block.lines().filter(|line| !line.is_empty()) {
                run(line);
                count += 1;
            }
        }
        for block in examples(&skill, "bash") {
            run(&block);
            count += 1;
        }
    }
    assert!(count > 25, "{count}");
}
