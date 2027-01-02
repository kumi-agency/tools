use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::Instant;

use ash::capture::Mode;
use ash::cmdline::Script;
use ash::config::variable;
use ash::config::{self, Config};
use ash::fold;
use ash::jobs;
use ash::model::{Envelope, Error, ErrorCode};
use ash::output::{self, Target};
use ash::protocol::Status;
use ash::rerun;
use ash::session::{Session, State};
use ash::targets::{self, Aim};
use ash::text::Text;

use super::{Context, Response, input};
use crate::cli::{HowArgs, RunArgs};
use crate::hints;

pub fn run(
    context: &Context,
    args: RunArgs,
    call: &hints::Call,
    called_at: Instant,
) -> Result<Response, Error> {
    let options = args.how.limits(&context.limits)?;
    let words: Vec<Text> = args.command.into_iter().map(Text).collect();
    let aims = args.targets.aims;
    let session = context.session()?;
    let script = script(context, &session, &aims, &words, args.shell, call)?;
    let state = session.state()?;
    let mut places = targets::resolve(&aims, &state, &context.current)?;
    let files = args.env.paths(&context.current);
    for place in &mut places {
        place.own_env.files.clone_from(&files);
    }
    let input = input::choose(args.how.stdin, &script, places.len())?;
    let request = jobs::Run {
        places,
        script,
        takes_stdin: input.is_given(),
        capture: Mode::Merged,
        options,
        called_at,
    };
    execute(
        context,
        "run",
        (&session, &state),
        request,
        &args.how,
        |targets| {
            input::add_note(input, &mut targets[0]);
            call.add_notes(targets, &words);
        },
    )
}

pub fn execute(
    context: &Context,
    command: &'static str,
    (session, state): (&Session, &State),
    request: jobs::Run,
    how: &HowArgs,
    amend: impl FnOnce(&mut [Target]),
) -> Result<Response, Error> {
    let config = Config::resolve(&request.options, variable)?;
    let compares = config::compares(variable)? && !how.full;
    let mut result = jobs::run(request, session, state, &config)?;
    if compares && !how.raw && !context.is_json {
        rerun::compare_all(&mut result.targets, session);
    }
    amend(&mut result.targets);
    show(context, command, session, result, &config, how.raw)
}

pub fn show(
    context: &Context,
    command: &'static str,
    session: &Session,
    mut call: jobs::Call,
    config: &Config,
    is_raw: bool,
) -> Result<Response, Error> {
    let answer = answer(context, command, &call, config, is_raw)?;
    let answer = match !is_raw && call.has_lost_logs(session) {
        true => self::answer(context, command, &call, config, is_raw)?,
        false => answer,
    };
    let ended = call.targets.iter().filter(|target| !target.is_open());
    let size = |target: &Target| target.log.metadata().map_or(0, |log| log.len());
    Ok(Response {
        printed: Some(ended.map(size).sum()),
        ..answer
    })
}

fn answer(
    context: &Context,
    command: &'static str,
    call: &jobs::Call,
    config: &Config,
    is_raw: bool,
) -> Result<Response, Error> {
    let targets = &call.targets[..];
    let exit = output::exit_code(targets, call.signal);
    let failed = |error: io::Error| Error::io(format!("cannot read a log: {error}"));
    if is_raw {
        return print_raw(targets, exit).map_err(failed);
    }
    if context.is_json {
        let (data, truncated, next) = output::json(targets, config, call.signal).map_err(failed)?;
        let envelope = Envelope {
            truncated,
            next,
            ..Envelope::new(command, exit == 0, data)
        };
        return Ok(Response::json(&envelope, exit));
    }
    let text = output::text(targets, config).map_err(failed)?;
    Ok(Response {
        exit,
        ..Response::said(text)
    })
}

pub fn script(
    context: &Context,
    session: &Session,
    aims: &[Aim],
    words: &[Text],
    shell: Option<OsString>,
    call: &hints::Call,
) -> Result<Script, Error> {
    if let Some(text) = shell {
        return Ok(Script::from_shell(&Text(text)));
    }
    if let [line] = words
        && !call.has_dashes
    {
        let line = line.0.to_str();
        let line = line.ok_or_else(|| Error::usage("the command line is not valid Unicode"))?;
        return Script::parse(line).map_err(|problem| {
            let dirs = given_dirs(aims, session, context);
            let message = call.explain(&problem, line, &dirs);
            Error::new(ErrorCode::UnsupportedSyntax, message)
        });
    }
    Script::from_argv(words).ok_or_else(|| {
        let message = "there is no command to run\nuse: ash run -- PROGRAM [ARGUMENT]...";
        Error::usage(message)
    })
}

fn given_dirs(aims: &[Aim], session: &Session, context: &Context) -> Vec<PathBuf> {
    let given = aims.iter().map(|aim| match aim {
        Aim::Dir(dir) => Some(dir.clone()),
        _ => None,
    });
    let given: Option<Vec<PathBuf>> = given.collect();
    let Ok(state) = session.state() else {
        return given.unwrap_or_default();
    };
    match given {
        Some(given) if !given.is_empty() || state.current().is_none() => given,
        _ => {
            let places = targets::resolve(aims, &state, &context.current);
            let places = places.into_iter().flatten();
            places.map(|place| place.dir.into()).collect()
        }
    }
}

fn print_raw(targets: &[Target], exit: i32) -> io::Result<Response> {
    let is_single = targets.len() == 1;
    let mut error = String::new();
    let mut out = io::stdout().lock();
    let mut gone_out = 0;
    for target in targets {
        let notes = target.why_it_fails().into_iter().chain(target.notes());
        let notes = notes.map(|note| format!("[ash] {note}\n"));
        let notes: String = notes.collect();
        let mut print = |text: &[u8]| {
            gone_out += text.len() as u64;
            let _ = out.write_all(text);
        };
        if !is_single {
            print(target.head().as_bytes());
        }
        let mut last = b'\n';
        copy_log(target, |bytes| {
            last = *bytes.last().unwrap_or(&last);
            print(bytes);
        })?;
        if is_single {
            if target.outcome.status != Status::Exited || target.outcome.mismatch.is_some() {
                error += &target.head();
            }
            error += &notes;
            error += &target.raw_note();
            if target.is_open() {
                error += &target.open_hints(None);
            }
        } else {
            let end = if last == b'\n' { "" } else { "\n" };
            let note = target.raw_note();
            print(format!("{end}{notes}{note}\n").as_bytes());
        }
    }
    if !is_single {
        let summary = output::summary(targets, usize::MAX);
        gone_out += summary.len() as u64;
        let _ = out.write_all(summary.as_bytes());
    }
    Ok(Response {
        error,
        exit,
        gone_out,
        ..Response::said(String::new())
    })
}

pub fn copy_log(target: &Target, sink: impl FnMut(&[u8])) -> io::Result<()> {
    match fold::open(&target.log)? {
        Some(file) => copy(target.secrets.reader(file), sink),
        None => Ok(()),
    }
}

pub fn copy(mut from: impl Read, mut sink: impl FnMut(&[u8])) -> io::Result<()> {
    fold::read_pieces(&mut from, |piece| {
        sink(piece);
        ControlFlow::Continue(())
    })
}
