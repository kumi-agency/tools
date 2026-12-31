use std::env;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

pub const NAME: &str = "guide";

const HEAD: &str = include_str!("guide/head.md");
const TAIL: &str = include_str!("guide/tail.md");

pub const WITH_OTHERS: (&str, &str) = ("{{together}}", include_str!("guide/together.md"));

const PARTS: [(&str, &str, &str); 5] = [
    (
        "ard",
        "reads and searches code, history and logs",
        include_str!("guide/ard.md"),
    ),
    (
        "aed",
        "edits, moves and renames code in several files at once",
        include_str!("guide/aed.md"),
    ),
    (
        "ash",
        "runs builds, tests and servers",
        include_str!("guide/ash.md"),
    ),
    (
        "arc",
        "does so on other machines",
        include_str!("guide/arc.md"),
    ),
    (
        "aho",
        "keeps decisions, next steps and notes",
        include_str!("guide/aho.md"),
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Guide {
    pub topic: &'static str,
    pub text: String,
}

fn joined(items: &[String]) -> String {
    match items {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => items.concat(),
    }
}

fn is_installed(program: &str) -> bool {
    let own = env::current_exe().ok();
    let own = own.as_deref().and_then(Path::parent).map(Path::to_owned);
    let path = env::var_os("PATH").unwrap_or_default();
    let folders = own.into_iter().chain(env::split_paths(&path));
    let file = format!("{program}{}", env::consts::EXE_SUFFIX);
    let mut found = folders.map(|folder| folder.join(&file));
    let found = found.find(|file| file.is_file());
    found.is_some_and(|file| is_ours(&file, program))
}

fn is_ours(file: &Path, program: &str) -> bool {
    let mut command = Command::new(file);
    let command = command.arg("--version").stdin(Stdio::null());
    let output = command.stderr(Stdio::null()).output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    let version = String::from_utf8_lossy(&output);
    let version = version.strip_prefix(program);
    let version = version.and_then(|rest| rest.strip_prefix(' '));
    version.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

pub fn guide(own: &str) -> Guide {
    Guide {
        topic: NAME,
        text: text(|program| program == own || is_installed(program)),
    }
}

fn text(is_there: impl Fn(&str) -> bool) -> String {
    let parts = PARTS.iter().filter(|(name, ..)| is_there(name));
    let parts: Vec<_> = parts.collect();
    let of = |part: fn(&(&str, &str, &str)) -> String| -> String {
        joined(&parts.iter().map(|one| part(one)).collect::<Vec<_>>())
    };
    let also = match is_there("arc") {
        true => ", or work on another machine",
        false => "",
    };
    let head = HEAD
        .replace("{{what}}", &of(|(name, what, _)| format!("{name} {what}")))
        .replace("{{also}}", also)
        .replace("{{names}}", &of(|(name, ..)| (*name).to_owned()));
    let bodies: String = parts.iter().map(|(.., body)| *body).collect();
    head + &bodies + TAIL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_installed_is_named() {
        let all = text(|_| true);
        assert!(all.starts_with("---\nname: agent-tools\ndescription: ard reads "));
        assert!(
            all.contains("\n---\n\n# ard, aed, ash, arc and aho\n"),
            "{all}"
        );
        assert!(
            all.ends_with("lists the commands.\n") && !all.contains("{{"),
            "{all}"
        );
        let without_aho = text(|name| name != "aho");
        for (guide, limit) in [(&all, 4220), (&without_aho, 3850)] {
            let count = guide.chars().count();
            assert!(count <= limit, "{count}");
        }
        let description = all.lines().nth(2).unwrap();
        assert!(!description["description: ".len()..].contains(": "));
        let one = text(|name| name == "ard");
        assert!(one.contains("\n---\n\n# ard\n"), "{one}");
        for part in [
            "`aed` edits",
            "ash run",
            "ash eval",
            "arc ",
            "aho add",
            "another machine",
        ] {
            assert!(all.contains(part), "{part}");
            assert!(!one.contains(part), "{part}: {one}");
        }
    }
}
