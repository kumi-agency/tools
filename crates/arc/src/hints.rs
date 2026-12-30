use std::ffi::OsString;
use std::path::Path;

use arc::config::check_name;
use ash::text::command_line;
use clap::{Arg, Command};

use crate::cli::option;

struct Places {
    nodes: Vec<String>,
    dir: Option<String>,
    verb: String,
    rest: Vec<OsString>,
    operands: Vec<usize>,
}

impl Places {
    fn of(cli: &Command, args: &[OsString]) -> Option<Self> {
        let is_verb = |word: &str| cli.get_subcommands().any(|verb| verb.get_name() == word);
        let mut nodes = Vec::new();
        let (mut dir, mut verb) = (None, None);
        let mut rest = Vec::new();
        let mut operands = Vec::new();
        let mut index = 1;
        while let Some(arg) = args.get(index) {
            let text = arg.to_string_lossy();
            index += 1;
            if text == "--" {
                rest.push(arg.clone());
                break;
            }
            let short = |sign: &str| {
                let joined = text
                    .strip_prefix(sign)
                    .filter(|_| !text.starts_with("--"))?;
                Some(match joined {
                    "" => args.get(index)?.to_string_lossy().into_owned(),
                    joined => joined.to_owned(),
                })
            };
            if let Some(node) = short("-n") {
                index += usize::from(text == "-n");
                nodes.push(node);
            } else if let Some(given) = short("-C") {
                index += usize::from(text == "-C");
                dir = Some(given);
            } else if verb.is_none() && !text.starts_with('-') {
                match is_verb(&text) {
                    true => verb = Some(text.into_owned()),
                    false if text.starts_with('@') && dir.is_none() => dir = Some(text.into()),
                    false if check_name(&text).is_ok() && nodes.is_empty() => {
                        nodes.push(text.into_owned());
                    }
                    false => return None,
                }
            } else {
                rest.push(arg.clone());
                let before = match verb.as_deref() {
                    Some("run") => 1,
                    Some("start") => 2,
                    _ => usize::MAX,
                };
                let known = verb.as_deref().and_then(|verb| cli.find_subcommand(verb));
                let known: Vec<&Arg> = known.map_or(Vec::new(), |it| it.get_arguments().collect());
                if let Some((_, 2)) = option(&known, arg) {
                    rest.extend(args.get(index).cloned());
                    index += 1;
                } else if !text.starts_with('-') {
                    operands.push(rest.len() - 1);
                    if operands.len() == before {
                        break;
                    }
                }
            }
        }
        rest.extend(args.get(index..).unwrap_or_default().iter().cloned());
        Some(Self {
            nodes,
            dir,
            verb: verb?,
            rest,
            operands,
        })
    }

    fn command(self) -> Option<String> {
        let Self {
            nodes,
            dir,
            verb,
            mut rest,
            operands,
        } = self;
        let mut words: Vec<OsString> = vec!["arc".into(), (&verb).into()];
        let first = nodes.first();
        match &*verb {
            "run" | "start" | "forward" => {
                let has_node = |arg: &OsString| arg.to_string_lossy().contains(':');
                match first {
                    Some(node) if verb == "start" => {
                        let name = rest
                            .get_mut(*operands.first()?)
                            .filter(|name| !has_node(name))?;
                        *name = format!("{node}:{}", name.to_string_lossy()).into();
                    }
                    _ => nodes
                        .iter()
                        .for_each(|node| words.extend(["-n".into(), node.into()])),
                }
                if let Some(dir) = dir.filter(|_| verb != "forward") {
                    words.extend(["-C".into(), dir.into()]);
                }
            }
            "push" | "pull" => {
                let (there, here) = match &*verb {
                    "push" => (*operands.get(1)?, operands[0]),
                    _ => (*operands.first()?, *operands.get(1)?),
                };
                let remote = rest[there].to_string_lossy().into_owned();
                if let Some(node) = first.filter(|_| !remote.contains(':')) {
                    rest[there] = format!("{node}:{remote}").into();
                }
                if let Some(dir) = dir {
                    rest[here] = match rest[here] == "." {
                        true => dir.into(),
                        false => Path::new(&dir).join(&rest[here]).into(),
                    };
                }
            }
            "status" | "stop" if operands.is_empty() => words.push(first?.into()),
            "log" | "wait" | "stop" | "status" => {
                for index in operands.iter().filter(|_| first.is_some()) {
                    let job = &mut rest[*index];
                    let text = job.to_string_lossy().into_owned();
                    let separator = match text.starts_with(|c: char| c.is_ascii_digit()) {
                        true => '#',
                        false => ':',
                    };
                    if !text.contains(['#', ':']) {
                        *job = format!("{}{separator}{text}", first?).into();
                    }
                }
            }
            "node" => {
                let is_alone = operands.len() == 1;
                rest.extend(first.filter(|_| is_alone).map(OsString::from));
            }
            _ => return None,
        }
        words.extend(rest);
        Some(command_line(&words))
    }
}

pub fn for_place(cli: &Command, args: &[OsString]) -> Option<String> {
    let command = Places::of(cli, args)?.command()?;
    let given = args.iter().skip(1).cloned();
    let given: Vec<OsString> = std::iter::once("arc".into()).chain(given).collect();
    if command == command_line(&given) {
        return None;
    }
    Some(format!(
        "the node and the directory are in the wrong place\nuse: {command}"
    ))
}
