use std::ffi::OsString;

use crate::entries::Kind;

fn translated(words: &[OsString]) -> Option<Vec<OsString>> {
    let [first, rest @ ..] = words else {
        return None;
    };
    let first = first.to_str()?;
    let with = |start: &[&str], rest: &[OsString]| {
        let start = start.iter().map(OsString::from);
        Some(start.chain(rest.iter().cloned()).collect())
    };
    let second = rest.first().and_then(|word| word.to_str());
    match (first, second) {
        ("note", Some("add")) => match rest.get(1).is_some_and(|word| word != "-") {
            true => with(&["add", "note"], &rest[1..]),
            false => with(&["add"], &rest[1..]),
        },
        ("note", Some("list")) => with(&["notes"], &rest[1..]),
        ("note", Some("show")) => with(&["show"], &rest[1..]),
        ("note", Some("rm")) => with(&["rm"], &rest[1..]),
        ("note", _) | ("remember" | "keep", _) => with(&["add", "note"], rest),
        ("handover", Some(_)) => with(&["add", "next"], rest),
        ("handover" | "list" | "ls" | "status" | "read", _) => with(&[], &[]),
        ("remove" | "delete" | "del", _) => with(&["rm"], rest),
        ("finish" | "complete" | "check", _) => with(&["done"], rest),
        _ => with(&["add"], words).filter(|_| Kind::of(first).is_some()),
    }
}

pub fn for_unknown(words: &[OsString]) -> Option<String> {
    let first = words.first()?.to_string_lossy();
    let rest = translated(words)?;
    let args: Vec<OsString> = [OsString::from("aho")].into_iter().chain(rest).collect();
    let command = ard::resume::command_line(&args)?;
    Some(format!("there is no 'aho {first}'; use: {command}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_called_otherwise_elsewhere_leads_to_the_command() {
        for (words, expected) in [
            (
                &["note", "add", "a.rs", "f", "x y"][..],
                "aho add note a.rs f 'x y'",
            ),
            (&["note", "add", "-"], "aho add -"),
            (&["note", "list", "src"], "aho notes src"),
            (&["note", "show", "n1"], "aho show n1"),
            (&["note", "rm", "n1"], "aho rm n1"),
            (&["handover"], "aho"),
            (&["handover", "x"], "aho add next x"),
            (&["next", "x"], "aho add next x"),
            (&["list"], "aho"),
        ] {
            let words: Vec<OsString> = words.iter().map(OsString::from).collect();
            let hint = for_unknown(&words).unwrap();
            let (_, command) = hint.split_once("use: ").unwrap();
            assert_eq!(command.replace('"', "'"), expected);
        }
        assert!(for_unknown(&["xyz".into()]).is_none());
    }
}
