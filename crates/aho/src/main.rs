mod cli;
mod entries;
mod evidence;
mod handover;
mod hints;
mod input;
mod skills;
mod unsolved;

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ard::config::{Config, OnInvalid};
use ard::model::{Envelope, Error, ErrorCode, ExitCode};
use ard::notes::NoteData;
use ard::session::{Session, Source};
use ard::symbol::NotFound;
use ard::{elsewhere, names, notes};
use clap::Parser;
use clap::error::ErrorKind;
use serde::Serialize;

use cli::{Cli, Command};
use entries::{Entry, Kind, Store};
use evidence::Judge;
use input::{Given, Id, Input};

static SESSION: OnceLock<String> = OnceLock::new();

pub fn aho(rest: &str) -> String {
    match SESSION.get() {
        Some(id) => format!("aho --session {id} {rest}"),
        None => format!("aho {rest}"),
    }
}

struct Output {
    out: String,
    error: String,
    code: ExitCode,
}

impl Output {
    fn said(out: String) -> Self {
        Self {
            out,
            error: String::new(),
            code: ExitCode::Success,
        }
    }

    fn refused(command: Option<&'static str>, error: Error, is_json: bool) -> Self {
        let code = error.code.exit_code();
        match is_json {
            true => Self {
                code,
                ..Self::said(Envelope::failure(command, error).to_json() + "\n")
            },
            false => Self {
                out: String::new(),
                error: names::in_message(&format!("error: {error}\n")),
                code,
            },
        }
    }

    fn print(self) -> std::process::ExitCode {
        let _ = io::stdout().write_all(self.out.as_bytes());
        let _ = io::stderr().write_all(self.error.as_bytes());
        self.code.into()
    }
}

#[derive(Serialize)]
struct AddedData {
    session: String,
    session_source: Source,
    entries: Vec<Entry>,
    notes: Vec<NoteData>,
}

#[derive(Serialize)]
struct RemovedData {
    session: String,
    session_source: Source,
    removed: Vec<String>,
}

fn main() -> std::process::ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().collect();
    let options = args.iter().skip(1).take_while(|arg| *arg != "--");
    let is_json = options.clone().any(|arg| arg == "--json");
    if let Err(error) = go_elsewhere(&mut args) {
        return Output::refused(None, error, is_json).print();
    }
    let output = match Cli::try_parse_from(&args) {
        Ok(cli) => run(&cli),
        Err(error) => explain(&error, &args, is_json),
    };
    output.print()
}

fn words(args: &[OsString]) -> &[OsString] {
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        if ["--max-chars", "--session"].iter().any(|name| arg == name) {
            index += 2;
        } else if arg.as_encoded_bytes().starts_with(b"-") {
            index += 1;
        } else {
            break;
        }
    }
    args.get(index..).unwrap_or_default()
}

fn explain(error: &clap::Error, args: &[OsString], is_json: bool) -> Output {
    let words = words(args);
    let command = words.first().and_then(|word| word.to_str());
    let command = command.and_then(skills::name_of);
    match error.kind() {
        ErrorKind::DisplayHelp => return Output::said(skills::of(command).text),
        ErrorKind::DisplayVersion => return Output::said(error.to_string()),
        _ => {}
    }
    let hint = match error.kind() {
        ErrorKind::InvalidSubcommand => hints::for_unknown(words),
        _ => None,
    };
    let message = hint.unwrap_or_else(|| {
        let mut text = error.to_string();
        if command == Some("add") && text.contains("unexpected argument '-") {
            let end = text.find("\n\n").unwrap_or(text.len());
            text.insert_str(
                end,
                "\n\n  tip: put '--' before a text that starts with '-'",
            );
        }
        let text = text.trim();
        text.strip_prefix("error: ").unwrap_or(text).to_owned()
    });
    Output::refused(command, Error::new(ErrorCode::Usage, message), is_json)
}

fn go_elsewhere(args: &mut Vec<OsString>) -> Result<(), Error> {
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        if let Some(value) = arg.as_encoded_bytes().strip_prefix(b"-C") {
            let is_apart = value.is_empty();
            let value = unsafe { OsStr::from_encoded_bytes_unchecked(value) }.to_owned();
            let dir = match is_apart {
                false => Some(value),
                true => args.get(index + 1).cloned(),
            };
            let dir = dir.ok_or_else(|| {
                let message = "-C needs a directory, as in 'aho -C DIR'";
                Error::new(ErrorCode::Usage, message)
            })?;
            let given: Vec<OsString> = args.drain(index..=index + usize::from(is_apart)).collect();
            elsewhere::enter(names::expand_path(&dir)?.as_ref(), &given)?;
        } else if ["--max-chars", "--session"].iter().any(|name| arg == name) {
            index += 2;
        } else if arg.as_encoded_bytes().starts_with(b"-") {
            index += 1;
        } else if let Some(name) = names::alone(arg) {
            let dir = names::directory(name)?;
            let given = [args.remove(index)];
            elsewhere::enter(&dir, &given)?;
        } else {
            break;
        }
    }
    Ok(())
}

fn run(cli: &Cli) -> Output {
    let result = match (&cli.command, &cli.sessions[..]) {
        (Some(Command::Notes { .. }), _) => {
            if !cli.json {
                names::use_all();
            }
            list_notes(cli)
        }
        (_, [_, _, ..]) => Err(usage("only 'aho notes' takes several sessions")),
        (command, sessions) => {
            let given = sessions.first().map(String::as_str);
            if let Some(id) = given {
                let _ = SESSION.set(id.to_owned());
                ash::text::use_session_option(id);
            }
            if !cli.json && command.is_some() {
                names::use_all();
            }
            match command {
                None => show_all(cli, given),
                Some(Command::Add {
                    args,
                    replace,
                    line,
                    run,
                }) => match add(cli, given, args, replace.as_deref(), *line, *run) {
                    Ok(output) => Ok(output),
                    Err(not_found) => return with_choices(cli, not_found, args),
                },
                Some(Command::Done { ids }) => finish(cli, given, ids),
                Some(Command::Rm { ids }) => remove(cli, given, ids),
                Some(Command::Show { id, .. }) => show(cli, given, id),
                Some(Command::Skills { command }) => skill(cli, command.as_deref()),
                Some(Command::Notes { .. }) => unreachable!("it is above"),
            }
        }
    };
    result.unwrap_or_else(|error| Output::refused(Some(cli.name()), error, cli.json))
}

fn usage(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Usage, message)
}

fn config(cli: &Cli) -> Result<Config, Error> {
    let env = |name: &str| std::env::var_os(name);
    Config::resolve(&cli.limits(), OnInvalid::Reject, env)
}

fn respond(cli: &Cli, data: impl Serialize, text: impl FnOnce() -> String) -> Output {
    Output::said(match cli.json {
        true => Envelope::success(cli.name(), data).to_json() + "\n",
        false => text(),
    })
}

fn here() -> Result<PathBuf, Error> {
    std::env::current_dir().map_err(|error| {
        let message = format!("cannot use the current directory: {error}");
        Error::new(ErrorCode::Io, message)
    })
}

fn place() -> Result<PathBuf, Error> {
    let here = here()?;
    let here = ash::targets::whole_path(&here).unwrap_or(here);
    Ok(handover::place(&here).to_owned())
}

fn show_all(cli: &Cli, session: Option<&str>) -> Result<Output, Error> {
    let data = handover::read(Session::of_caller(session)?, &here()?)?;
    let max = cli.max_chars.map_or(handover::MAX_CHARS, NonZeroUsize::get);
    let text = data.text(max);
    Ok(respond(cli, data, || text))
}

fn add(
    cli: &Cli,
    given: Option<&str>,
    args: &[OsString],
    replace: Option<&str>,
    line: Option<NonZeroUsize>,
    run: Option<u64>,
) -> Result<Output, NotFound> {
    let config = config(cli)?;
    let session = Session::of_caller(given)?;
    let mut input = Input::parse(args, replace, line.map(NonZeroUsize::get), run)?;
    let (here, place) = (here()?, place()?);
    let judge = Judge::new(&here);
    let store = Store::open()?;
    let locked = match input.entries.is_empty() {
        true => None,
        false => Some(store.lock()?),
    };
    let mut handover = None;
    let mut entries = Vec::new();
    if let Some(locked) = &locked {
        let mut kept = locked.read(&session.id)?;
        for given in &mut input.entries {
            if let Some(run) = given.run {
                let kind = given.what.kind;
                let old = given.what.replace.filter(|_| kind.is_none());
                let old = old.and_then(|id| kept.find(id).ok());
                let kind = kind.or(old.map(|old| old.kind));
                let run = run_for(kind, run, &session.id, &here);
                given.what.run = Some(run.map_err(|error| given.unproven(error))?);
            }
            let added = kept.add(&given.what);
            let added = added.map_err(|error| given.failed(error))?;
            let doubt = judge.doubt_of(&added);
            let evidence = added.evidence.clone().told();
            entries.push(Entry {
                doubt,
                evidence,
                ..added
            });
        }
        kept.check_length()?;
        handover = Some(kept);
    }
    for given in &mut input.notes {
        if let Some(run) = given.run {
            let run = evidence::of_run(run, true, &session.id, &here);
            given.what.run = Some(run.map_err(|error| given.unproven(error))?);
        }
    }
    let added = match &input.notes[..] {
        [] => None,
        [
            Given {
                line: None, what, ..
            },
        ] => Some(notes::add(what, given, &config, &judge)?),
        items => {
            let items = items.iter();
            let items = items.map(|one| (one.line.unwrap_or(1), one.what.clone()));
            let items: Vec<(usize, notes::Item)> = items.collect();
            Some(notes::add_lines(&items, given, &config, &judge)?)
        }
    };
    if let (Some(locked), Some(handover)) = (&locked, handover) {
        locked.write(handover, &place)?;
    }
    let mut text = String::new();
    for entry in &entries {
        let doubt = entry.doubt.iter().map(|doubt| format!(" | {doubt}"));
        let doubt = doubt.collect::<String>();
        text += &format!("noted {} | {}{doubt}\n", entry.id, entry.kind.name());
    }
    text += &added
        .as_ref()
        .map(notes::Added::to_text)
        .unwrap_or_default();
    let data = AddedData {
        session: session.id,
        session_source: session.source,
        entries,
        notes: added.map_or(Vec::new(), |added| added.data()),
    };
    Ok(respond(cli, data, || text))
}

fn run_for(kind: Option<Kind>, run: u64, session: &str, here: &Path) -> Result<notes::Run, Error> {
    match kind {
        Some(kind @ (Kind::Rule | Kind::Next)) => Err(usage(format!(
            "a '{}' rests on no run; --run is for decision, failed and note",
            kind.name()
        ))),
        kind => evidence::of_run(run, kind != Some(Kind::Failed), session, here),
    }
}

fn with_choices(cli: &Cli, not_found: NotFound, args: &[OsString]) -> Output {
    let NotFound { error, choices } = not_found;
    let name = args.get(2).map(|name| name.to_string_lossy());
    let code = error.code.exit_code();
    match choices {
        Some(choices) if cli.json => Output {
            code,
            ..Output::said(choices.to_envelope(cli.name(), error).to_json() + "\n")
        },
        Some(choices) => Output {
            out: String::new(),
            error: names::in_message(&format!(
                "error: {error}\n{}",
                choices.to_text(&name.unwrap_or_default())
            )),
            code,
        },
        None => Output::refused(Some(cli.name()), error, cli.json),
    }
}

fn parse_ids(ids: &[String]) -> Result<(Vec<u64>, Vec<String>), Error> {
    let (mut entries, mut notes) = (Vec::new(), Vec::new());
    for id in ids {
        match Id::parse(id)? {
            Id::Entry(id) if !entries.contains(&id) => entries.push(id),
            Id::Note(id) if !notes.contains(&id) => notes.push(id),
            _ => {}
        }
    }
    Ok((entries, notes))
}

fn finish(cli: &Cli, given: Option<&str>, ids: &[String]) -> Result<Output, Error> {
    let session = Session::of_caller(given)?;
    let (ids, notes) = parse_ids(ids)?;
    if let Some(id) = notes.first() {
        let message = format!("{id} is a note, and only a 'next' can be done; to take it out: ");
        return Err(usage(message + &aho(&format!("rm {id}"))));
    }
    let store = Store::open()?;
    let locked = store.lock()?;
    let mut handover = locked.read(&session.id)?;
    let done = ids.iter().map(|id| handover.finish(*id));
    let done = done.collect::<Result<Vec<Entry>, Error>>()?;
    let left = handover.open();
    let left = left
        .filter(|entry| entry.kind == entries::Kind::Next)
        .count();
    locked.write(handover, &place()?)?;
    let ids: Vec<String> = done.iter().map(|entry| entry.id.to_string()).collect();
    let data = AddedData {
        session: session.id,
        session_source: session.source,
        entries: done,
        notes: Vec::new(),
    };
    Ok(respond(cli, data, || {
        format!("done {} | {left} next left\n", ids.join(", "))
    }))
}

fn remove(cli: &Cli, given: Option<&str>, ids: &[String]) -> Result<Output, Error> {
    let session = Session::of_caller(given)?;
    let (entries, notes) = parse_ids(ids)?;
    let (store, place) = (Store::open()?, place()?);
    if !entries.is_empty() {
        let locked = store.lock()?;
        let mut handover = locked.read(&session.id)?;
        for id in &entries {
            handover.remove(*id)?;
        }
        if !notes.is_empty() {
            notes::remove(&notes, given)?;
        }
        locked.write(handover, &place)?;
    } else {
        notes::remove(&notes, given)?;
    }
    let removed = entries.iter().map(u64::to_string).chain(notes);
    let data = RemovedData {
        session: session.id,
        session_source: session.source,
        removed: removed.collect(),
    };
    let text = format!("removed {}\n", data.removed.join(", "));
    Ok(respond(cli, data, || text))
}

fn list_notes(cli: &Cli) -> Result<Output, Error> {
    let Some(Command::Notes { paths, root, skip }) = &cli.command else {
        unreachable!("run() checks it");
    };
    let whole = |path: &PathBuf| names::expand_path(path.as_os_str()).map(PathBuf::from);
    let query = notes::Query {
        sessions: cli.sessions.clone(),
        paths: paths.iter().map(whole).collect::<Result<_, _>>()?,
        root: root.as_ref().map(whole).transpose()?,
        skip: *skip,
    };
    let limits = cli.limits();
    let list = notes::list(&query, &config(cli)?, &Judge::new(&here()?))?;
    let errors = list.errors().iter();
    let errors: String = errors.map(|error| format!("error: {error}\n")).collect();
    let code = match errors.is_empty() {
        true => ExitCode::Success,
        false => ExitCode::Error,
    };
    Ok(match cli.json {
        true => Output {
            code,
            ..Output::said(list.to_envelope(&limits).to_json() + "\n")
        },
        false => Output {
            out: list.to_text(&limits),
            error: errors,
            code,
        },
    })
}

fn show(cli: &Cli, given: Option<&str>, id: &str) -> Result<Output, Error> {
    let Some(Command::Show {
        root, skip, col, ..
    }) = &cli.command
    else {
        unreachable!("run() checks it");
    };
    let id = match Id::parse(id)? {
        Id::Note(id) => id,
        Id::Entry(id) => {
            let session = Session::of_caller(given)?;
            let kept = Store::open()?.read(&session.id)?;
            let entry = kept.as_ref().map(|kept| kept.find(id)).transpose()?;
            let entry = entry.ok_or_else(|| {
                let message = format!("session {} has no entry {id}", session.id);
                Error::new(ErrorCode::NotFound, message)
            })?;
            let state = match entry.done_at_ms {
                Some(_) => "done",
                None => entry.kind.name(),
            };
            let doubt = Judge::new(&here()?).doubt_of(entry);
            let run = entry.evidence.run.as_ref();
            let run = run.map(|run| format!("run {}", run.number));
            let parts = [Some(state.to_owned()), run, doubt.clone()];
            let state = parts.into_iter().flatten().collect::<Vec<_>>();
            let entry = Entry {
                evidence: entry.evidence.clone().told(),
                doubt,
                ..entry.clone()
            };
            return Ok(respond(cli, &entry, || {
                format!("{}\n{}\n", state.join(" | "), handover::entry_line(&entry))
            }));
        }
    };
    let root = root
        .as_ref()
        .map(|root| names::expand_path(root.as_os_str()));
    let root = root.transpose()?.map(PathBuf::from);
    let col = col.map(NonZeroUsize::get);
    let limits = cli.limits();
    let shown = notes::show(
        &id,
        root.as_deref(),
        *skip,
        col,
        &config(cli)?,
        &Judge::new(&here()?),
    )?;
    Ok(Output::said(match cli.json {
        true => shown.to_envelope(&limits).to_json() + "\n",
        false => shown.to_text(&limits),
    }))
}

fn skill(cli: &Cli, command: Option<&str>) -> Result<Output, Error> {
    let skill = skills::find(command)?;
    let text = skill.text.clone();
    Ok(respond(cli, skill, || text))
}
