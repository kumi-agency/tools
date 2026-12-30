use std::ffi::OsString;
use std::path::{Path, PathBuf};

use ard::similar;
use ash::cmdline::{Kind, Problem};
use ash::config::variable;
use ash::model::exit;
use ash::output::Target;
use ash::program;
use ash::session::is_name;
use ash::targets::split_name;
use ash::text::{Text, command_line};
use clap::Command;

use crate::cli::Given;

fn ash(args: &[&str], rest: &[OsString]) -> String {
    let args = ["ash"].iter().chain(args).map(OsString::from);
    let args: Vec<OsString> = args.chain(rest.iter().cloned()).collect();
    command_line(&args)
}

const WITH_DIRECTORY: [&str; 3] = ["run", "start", "eval"];

fn in_directory(verb: &str, dir: &OsString, rest: &[OsString]) -> String {
    let rest = &rest[usize::from(rest.first().is_some_and(|arg| arg == dir))..];
    match verb {
        verb if WITH_DIRECTORY.contains(&verb) => {
            let dir = dir.to_string_lossy();
            ash(&[verb, "-C", &dir], rest)
        }
        "again" => {
            let path = Path::new(dir);
            if let Some((name, _)) = split_name(path) {
                return ash(&[&format!("@{name}"), "again"], rest);
            }
            let last = path.canonicalize().ok();
            let last = last.as_deref().and_then(Path::file_name);
            let last = last.map(|name| name.to_string_lossy().to_lowercase());
            let name = last.filter(|name| is_name(name)).unwrap_or("dir".into());
            let bind = ash(&["bind", &name], std::slice::from_ref(dir));
            let again = ash(&[&format!("@{name}"), "again"], rest);
            format!("{bind} && {again}")
        }
        "use" => ash(&["use"], std::slice::from_ref(dir)),
        "status" | "end" | "stats" => ash(&[verb], rest),
        verb => ash(&[verb], rest),
    }
}

fn without_directory(args: &[OsString]) -> Option<(OsString, Vec<OsString>)> {
    let end = args.iter().position(|arg| arg == "--");
    let before = &args[..end.unwrap_or(args.len())];
    let given = |arg: &OsString| arg.to_str()?.strip_prefix("-C").map(str::to_owned);
    let at = before.iter().position(|arg| given(arg).is_some())?;
    let (dir, count) = match given(&args[at])? {
        dir if dir.is_empty() => (before.get(at + 1)?.clone(), 2),
        dir => (dir.into(), 1),
    };
    Some((dir, [&args[..at], &args[at + count..]].concat()))
}

pub fn for_place(args: &[OsString], cli: &Command) -> Option<String> {
    let first = args.get(1)?.to_str()?;
    let is_verb = |word: &OsString| {
        let mut verbs = cli.get_subcommands().map(Command::get_name);
        word.to_str()
            .is_some_and(|word| verbs.any(|verb| verb == word))
    };
    if first.starts_with("-C") {
        let (dir, rest) = without_directory(args)?;
        let command = match rest.get(1).filter(|word| is_verb(word)) {
            Some(verb) => in_directory(verb.to_str()?, &dir, &rest[2..]),
            None => {
                let dir = dir.to_string_lossy();
                ash(&["run", "-C", &dir], rest.get(1..).unwrap_or_default())
            }
        };
        return Some(format!("'-C' comes after a command of ash\nuse: {command}"));
    }
    if first.starts_with('@') {
        let (dir, verb) = (args.get(1)?, args.get(2)?);
        if !is_verb(verb) || verb == "again" {
            return None;
        }
        let verb = verb.to_str()?;
        let command = in_directory(verb, dir, &args[3..]);
        let program = ash(&[first, "--", verb], &args[3..]);
        return Some(format!(
            "'{verb}' is a command of ash, and after a name comes a program\nuse: {command}\n\
             to run the program {verb}: {program}"
        ));
    }
    let verb = args.get(1).filter(|word| is_verb(word))?.to_str()?;
    if WITH_DIRECTORY.contains(&verb) {
        return None;
    }
    let (dir, rest) = without_directory(&args[2..])?;
    let command = in_directory(verb, &dir, &rest);
    Some(format!("'ash {verb}' does not take '-C'\nuse: {command}"))
}

pub fn for_unknown(name: &str, rest: &[OsString], cli: &Command) -> Option<String> {
    let known = || {
        cli.get_subcommands()
            .flat_map(Command::get_name_and_visible_aliases)
    };
    if known().any(|known| known == name) || name == "help" {
        return None;
    }
    if name == "-c" {
        let text = rest.first().cloned().unwrap_or_else(|| "TEXT".into());
        let command = ash(&["run", "--shell"], &[text]);
        return Some(format!("{NOT_ALMQUIST}\nuse: {command}"));
    }
    let program = || {
        let words = [&[OsString::from(name)], rest].concat();
        match rest.is_empty() && name.contains([' ', '\n']) {
            true => ash(&["run"], &words),
            false => ash(&["run", "--"], &words),
        }
    };
    if name == "handover" {
        return Some(format!(
            "'ash handover' is a program of its own now, aho\nuse: {}",
            in_aho(rest)
        ));
    }
    if name.ends_with(".sh") && !name.contains(' ') {
        let command = ash(&["run", "--", "sh", name], rest);
        return Some(format!("{NOT_ALMQUIST}\nuse: {command}"));
    }
    let (name, rest) = match (name, rest) {
        ("daemon" | "sessions", [inner, rest @ ..]) => (inner.to_str()?, rest),
        ("daemon" | "sessions", []) => ("ps", rest),
        _ => (name, rest),
    };
    let dir = rest
        .first()
        .filter(|dir| !dir.to_string_lossy().starts_with('-'));
    let dir = dir.cloned().unwrap_or_else(|| "DIR".into());
    let unknown = || format!("no command is called '{name}'");
    let use_dir = || ash(&["use"], std::slice::from_ref(&dir));
    let (reason, command) = match name {
        "cd" | "enter" | "entry" => (unknown(), use_dir()),
        "new" => {
            let reason = "sessions start by themselves, so there is no command for it";
            (reason.to_owned(), use_dir())
        }
        "exit" | "quit" | "close" | "clean" => (unknown(), "ash end".to_owned()),
        "list" | "ls" | "ps" | "jobs" => (unknown(), "ash status".to_owned()),
        "logs" | "tail" => (unknown(), ash(&["log"], rest)),
        "kill" => (unknown(), ash(&["stop"], rest)),
        "exec" => (unknown(), ash(&["run"], rest)),
        "bg" => (unknown(), ash(&["start", "NAME", "--"], rest)),
        "rerun" | "repeat" | "retry" => (unknown(), ash(&["again"], rest)),
        "script" | "js" => (unknown(), "ash eval 'CODE'".to_owned()),
        name if known().any(|known| known == name) => {
            let reason = "the commands for jobs stand by themselves";
            (reason.to_owned(), ash(&[name], rest))
        }
        _ => {
            let reason = unknown();
            let mut message = match similar::closest(name, known()) {
                Some(close) => format!("{reason}; did you mean 'ash {close}'?"),
                None => reason,
            };
            message += &format!("\nto run a program: {}", program());
            return Some(message);
        }
    };
    let mut message = format!("{reason}\nuse: {command}");
    let path = variable("PATH");
    let is_program = program::find(name.as_ref(), path.as_deref(), None, Path::new("/")).is_ok();
    if is_program && !matches!(name, "cd" | "bg" | "jobs") {
        message += &format!("\nto run the program {name}: {}", program());
    }
    Some(message)
}

const NOT_ALMQUIST: &str = "this ash runs commands for agents (kumi.agency), it is not the \
                            Almquist shell";

fn in_aho(rest: &[OsString]) -> String {
    let is_text = |arg: &&OsString| *arg == "-" || !arg.to_string_lossy().starts_with('-');
    let args: Vec<OsString> = match rest.iter().find(is_text) {
        _ if rest.iter().any(|arg| arg == "--hook") => {
            return "aho; it has no hook, so take 'ash handover --hook' out of the settings of \
                    Claude Code"
                .to_owned();
        }
        Some(text) if text.is_empty() => vec!["done".into(), "ID".into()],
        Some(_) => [&["add".into(), "next".into()], rest].concat(),
        None => rest.to_vec(),
    };
    command_line(&[&["aho".into()], &args[..]].concat())
}

pub struct Call {
    verb: Vec<OsString>,
    options: Vec<OsString>,
    pub has_dashes: bool,
}

impl Call {
    pub fn new(args: &[OsString], given: Option<Given>) -> Self {
        let Some(given) = given else {
            return Self {
                verb: vec!["run".into()],
                options: args.get(2..).unwrap_or_default().to_vec(),
                has_dashes: false,
            };
        };
        let is_option = |(index, arg): &(usize, &OsString)| {
            *index != given.verb && Some(*index) != given.name && *arg != "--"
        };
        let before = args[..given.start].iter().enumerate().skip(1);
        let options = before.filter(is_option).map(|(_, arg)| arg.clone());
        let verb = [Some(given.verb), given.name].into_iter().flatten();
        Self {
            verb: verb.map(|index| args[index].clone()).collect(),
            options: options.collect(),
            has_dashes: given.has_dashes,
        }
    }

    fn with(&self, rest: &[&str]) -> String {
        let rest: Vec<OsString> = rest.iter().map(OsString::from).collect();
        self.write(&self.options, &rest)
    }

    fn write(&self, options: &[OsString], rest: &[OsString]) -> String {
        ash(&[], &[&self.verb, options, rest].concat())
    }

    fn without_dirs(&self) -> Vec<OsString> {
        let mut options = Vec::new();
        let mut given = self.options.iter();
        while let Some(option) = given.next() {
            let text = option.to_string_lossy();
            if text == "-C" || text == "-s" {
                given.next();
            } else if text != "--all" && !text.starts_with("-C") && !text.starts_with("-s") {
                options.push(option.clone());
            }
        }
        options
    }

    pub fn explain(&self, problem: &Problem, line: &str, dirs: &[PathBuf]) -> String {
        if is_file(line, dirs) {
            let command = self.with(&["--", line]);
            return format!("{problem}\nif it is the path of a program: {command}");
        }
        match &problem.kind {
            Kind::Malformed => problem.to_string(),
            Kind::Unsupported if problem.found == "&" => {
                let program = line.trim_end().strip_suffix('&');
                let command: Vec<OsString> = match program {
                    Some(program) if !program.contains('&') => vec![program.trim_end().into()],
                    _ => vec!["--".into(), "PROGRAM".into()],
                };
                let command = ash(&["start", "NAME"], &[&self.options[..], &command].concat());
                format!("{problem}\nto leave it running: {command}")
            }
            Kind::Unsupported => {
                format!(
                    "{problem}\na shell can run it: {}",
                    self.with(&["--shell", line])
                )
            }
            Kind::ChangeDirectory { dir, rest } => {
                let mut args = self.without_dirs();
                let current = [PathBuf::new()];
                let dirs = if dirs.is_empty() { &current[..] } else { dirs };
                let dirs = dirs.iter().map(|base| base.join(dir).into_os_string());
                let args_of_dirs: Vec<OsString> = dirs.collect();
                for dir in &args_of_dirs {
                    args.extend(["-C".into(), dir.clone()]);
                }
                if rest.is_empty() {
                    args.extend(["--".into(), "PROGRAM".into()]);
                } else {
                    args.push(rest.into());
                }
                let mut message = format!("{problem}\nuse: {}", self.write(&args, &[]));
                if let [dir] = &args_of_dirs[..] {
                    let command = ash(&["use"], std::slice::from_ref(dir));
                    message += &format!("\nor, for all commands that follow: {command}");
                }
                message
            }
        }
    }

    pub fn add_notes(&self, targets: &mut [Target], words: &[Text]) {
        let Some(name) = words.first().map(Text::shown) else {
            return;
        };
        let is_line = words.len() == 1 && !self.has_dashes;
        let note = if is_line {
            let dirs: Vec<PathBuf> = targets.iter().map(|target| (&target.dir).into()).collect();
            if name.contains(' ') && is_file(&name, &dirs) {
                let command = self.with(&["--", &name]);
                format!("if it is the path of a program: {command}")
            } else if cfg!(windows) && name.contains('|') {
                "a long output is cut without 'tail' or 'head', and 'ash log' prints the rest"
                    .to_owned()
            } else {
                return;
            }
        } else if words.len() == 1 && name.contains([' ', '&', '|', ';', '>', '<']) {
            let command = self.with(&[&name]);
            format!("after '--', this is the name of a program; for a command line: {command}")
        } else if name.contains(' ') {
            "the first argument is the name of the program; put a whole command line into one \
             argument, without '--'"
                .to_owned()
        } else if let Some(slot) = name.strip_prefix('@') {
            let rest = words[1..].iter().map(|word| word.0.clone());
            let rest: Vec<OsString> = rest.skip_while(|word| word == "--").collect();
            let command = ash(&[&format!("@{slot}"), "--"], &rest);
            format!("a name takes the place of 'run': {command}")
        } else if name == "cd" {
            let dir = words.get(1).map_or("DIR".into(), Text::shown);
            let command = ash(&["run", "-C", &dir, "--", "PROGRAM"], &[]);
            format!("no 'cd' is needed: {command}")
        } else {
            return;
        };
        for target in targets {
            if target.outcome.exit_code == Some(exit::NOT_FOUND) && !target.outcome.notes.is_empty()
            {
                target.outcome.notes.push(note.clone());
            }
        }
    }
}

fn is_file(text: &str, dirs: &[PathBuf]) -> bool {
    let current = [PathBuf::new()];
    let dirs = if dirs.is_empty() { &current[..] } else { dirs };
    program::has_folder(text.as_ref()) && dirs.iter().any(|dir| dir.join(text).is_file())
}
