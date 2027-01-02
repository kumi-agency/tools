use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ash::config::variable;
use ash::config::{self, Config, Overrides};
use ash::eval::kept::{self, Call, How, Kept};
use ash::eval::{self, Command, End, Script, Unchecked};
use ash::fold::{cut, plural};
use ash::input;
use ash::model::{Envelope, Error, ErrorCode};
use ash::session::Session;
use ash::targets;
use ash::text::{Text, ash};
use serde::Serialize;
use serde_json::value::RawValue;

use super::{Context, Response};
use crate::cli::EvalArgs;

const MAX_NAMED: usize = 5;

#[derive(Serialize)]
struct EvalData {
    exit_code: i32,
    result: Option<Box<RawValue>>,
    console: String,
    log: Option<String>,
    stopped: Vec<Command>,
    left: Vec<Command>,
    script: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    reused: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unchecked: Vec<Unchecked>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

pub fn eval(context: &Context, args: EvalArgs, called_at: Instant) -> Result<Response, Error> {
    let config = Config::resolve(
        &Overrides {
            concurrency: args.concurrency,
            timeout: args.timeout,
            detach_after: Some(Duration::ZERO),
            ..context.limits.clone()
        },
        variable,
    )?;
    let memory = config::script_memory(variable)?;
    let session = context.session()?;
    let job_timeout = config::job_timeout(variable)?;
    let is_raw = args.raw;
    let Plan { code, how, calls } = plan(args, context, &session)?;
    let config = Config {
        timeout: how.timeout_ms.map_or(config.timeout, |limit| {
            Some(Duration::from_millis(limit)).filter(|limit| !limit.is_zero())
        }),
        concurrency: how.concurrency.unwrap_or(config.concurrency),
        ..config
    };
    let file = how.file.as_ref().map(|file| file.shown().into_owned());
    let script = Script {
        code,
        name: file.unwrap_or_else(|| "script".to_owned()),
        place: how.place.clone(),
        current: how.current.clone().into(),
        called_at,
        job_timeout,
        edits: how.edits.iter().cloned().map(PathBuf::from).collect(),
        memory,
    };
    let kept = Kept::new(&session, how, &script.code);
    let journal = kept.as_ref().map(|kept| kept.journal(calls));
    let mut outcome = eval::run(
        &script,
        session.clone(),
        &config,
        journal.unwrap_or_default(),
    )?;
    let kept = kept.map_err(|error| outcome.notes.push(error.message)).ok();
    let printed = Some(outcome.printed);
    let answer = if context.is_json {
        as_json(outcome, &session, kept.as_ref(), config.max_chars)
    } else {
        let max = (!is_raw).then_some(config.max_chars);
        as_text(outcome, &session, kept.as_ref(), max)
    };
    Ok(Response { printed, ..answer })
}

fn source(
    code: Option<OsString>,
    file: Option<&Path>,
    context: &Context,
) -> Result<(String, Option<PathBuf>), Error> {
    let example = "ash eval - <<'EOF' ... EOF";
    if let Some(file) = file {
        let name = file.display().to_string();
        let text = std::fs::read_to_string(context.current.join(file));
        let text =
            text.map_err(|error| Error::io(format!("cannot read the script {name}: {error}")))?;
        return Ok((text, Some(file.to_owned())));
    }
    let Some(code) = code else {
        let message = format!("there is no script\nuse: {example}\nor: ash eval -f FILE");
        return Err(Error::usage(message));
    };
    if code == "-" {
        let mut text = String::new();
        let read = io::stdin().read_to_string(&mut text);
        read.map_err(|error| Error::io(format!("cannot read the script: {error}")))?;
        return Ok((text, None));
    }
    let code = code.into_string();
    let code = code.map_err(|_| Error::usage("the script is not valid Unicode"))?;
    Ok((code, None))
}

fn notes(outcome: &eval::Outcome, kept: Option<&Kept>) -> Vec<String> {
    let mut notes = Vec::new();
    match &outcome.end {
        End::Failed(error) => notes.push(error.message.clone()),
        End::Signal(signal) => notes.push(format!("the script was ended by signal {signal}")),
        End::Returned(_) => {}
    }
    if !outcome.stopped.is_empty() {
        let count = plural(outcome.stopped.len(), "command");
        let names = names(&outcome.stopped, |command| {
            let number = command
                .run
                .map_or("not started".to_owned(), |run| format!("#{run}"));
            format!("{} ({number})", cut(&command.command, 60))
        });
        let is_job = |command: &Command| command.job.is_some();
        let hint = match outcome.end {
            End::Returned(_) if outcome.stopped.iter().all(is_job) => {
                "; with `keep: true`, a job goes on"
            }
            End::Returned(_) => "; `await` the promise of a command to get its result",
            _ => "",
        };
        notes.push(format!("ended with the script: {count}: {names}{hint}"));
    }
    notes.extend(unchecked(outcome));
    if !outcome.left.is_empty() {
        let names = names(&outcome.left, |command| {
            let run = command.run.map(|run| run.to_string());
            command.job.clone().or(run).unwrap_or_default()
        });
        let end = ash("stop NAME");
        notes.push(format!(
            "still running in the background: {names}; to end one: {end}"
        ));
    }
    notes.extend(outcome.notes.iter().cloned());
    if outcome.is_console_cut {
        notes.push("the console has more than 16 MB, and the rest is gone".to_owned());
    }
    if !outcome.changed.is_empty() {
        let file = |(path, (added, removed)): (&String, &(u64, u64))| {
            format!("{path} +{added} -{removed}")
        };
        let files: Vec<String> = outcome.changed.iter().take(MAX_NAMED).map(file).collect();
        let more = match outcome.changed.len().saturating_sub(MAX_NAMED) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        notes.push(format!("changed: {}{more}", files.join(", ")));
    }
    if let [first, .., last] | [first @ last] = &outcome.reused[..] {
        let runs = match first == last {
            true => format!("#{first}"),
            false => format!("#{first} to #{last}"),
        };
        let count = plural(outcome.reused.len(), "call");
        notes.push(format!(
            "{count} not made again, with the results of before: {runs}; --fresh makes all again"
        ));
    }
    notes.extend(kept.and_then(|kept| how_to_go_on(outcome, kept)));
    notes
}

fn unchecked(outcome: &eval::Outcome) -> Vec<String> {
    let (failed, others): (Vec<&Unchecked>, Vec<&Unchecked>) =
        outcome.unchecked.iter().partition(|run| run.has_failed);
    let list = |runs: &[&Unchecked]| {
        names(runs, |run| {
            let command = run.command.replace('\n', " ");
            format!("#{} {} ({})", run.run, cut(&command, 60), run.result)
        })
    };
    let mut notes = Vec::new();
    if !failed.is_empty() {
        let exit = match outcome.hides_failure() {
            true => "; the exit code is 1 because of that, unless the script reads `ok` or `code`",
            false => "",
        };
        let failed = list(&failed);
        notes.push(format!(
            "failed, but the script has not looked: {failed}{exit}"
        ));
    }
    if !others.is_empty() {
        notes.push(list(&others));
    }
    notes
}

fn how_to_go_on(outcome: &eval::Outcome, kept: &Kept) -> Option<String> {
    let End::Failed(error) = &outcome.end else {
        return None;
    };
    let Kept { number, how, .. } = kept;
    let command = match &how.file {
        Some(file) => format!("-f {}", ash::text::command_line(&[file.shown().as_ref()])),
        None => number.to_string(),
    };
    let calls = match kept.calls().len() {
        0 => "",
        _ => "; finished calls are not made again",
    };
    Some(match (&outcome.wanted_edit, &how.file) {
        (Some(option), _) if error.message.contains(option.as_str()) => {
            let resume = ash(&format!("eval {command} --resume {option}"));
            format!("to go on: {resume}{calls}")
        }
        _ if error.code == ErrorCode::ScriptTimeout => {
            let resume = ash(&format!("eval {command} --resume --timeout 10m"));
            format!("to go on: {resume}{calls}")
        }
        (_, Some(_)) => {
            let resume = ash(&format!("eval {command} --resume"));
            format!("to go on after a change: {resume}{calls}")
        }
        (_, None) => {
            let fix = ash(&format!("eval {number} --fix 'OLD' 'NEW'"));
            format!("the script is kept; to change it and go on: {fix}{calls}")
        }
    })
}

struct Plan {
    code: String,
    how: How,
    calls: Vec<Call>,
}

fn plan(mut args: EvalArgs, context: &Context, session: &Session) -> Result<Plan, Error> {
    let named = args.code.as_deref().and_then(OsStr::to_str);
    let is_file = named.is_some_and(|code| {
        let is_word = code != "-" && !code.contains(char::is_whitespace);
        is_word && code.parse::<u64>().is_err() && context.current.join(code).is_file()
    });
    if is_file {
        args.file = args.code.take().map(PathBuf::from);
    }
    let is_again = args.resume || args.fresh || args.patch || !args.fix.is_empty();
    let reads_input = args.patch || args.code.as_deref().is_some_and(|code| code == "-");
    let has_script = is_again || args.code.is_some() || args.file.is_some();
    if !has_script && input::can_be_script() {
        args.code = Some("-".into());
    } else if has_script && !reads_input && input::is_left_over() {
        return Err(Error::usage(
            "nothing reads the input of this call, since it has its script already\nto give a \
                 text to a command: ash.run(['python3', '-'], { input: TEXT })\nto run it without \
                 the input, add: < /dev/null",
        ));
    }
    let aims = args.target.aims();
    let has_aim = !aims.is_empty();
    let place = || -> Result<_, Error> {
        let place = targets::resolve(&aims, &session.state()?, &context.current)?;
        Ok(place.into_iter().next().expect("there is one"))
    };
    let timeout_ms = args.timeout.map(|limit| limit.as_millis() as u64);
    let edits = args.edit.into_iter().map(Text::from);
    if !is_again || args.file.is_some() {
        let calls = match (args.resume, &args.file) {
            (true, Some(file)) => {
                let before = Kept::latest(session, &context.current, Some(file))?;
                if has_aim { Vec::new() } else { before.calls() }
            }
            _ => Vec::new(),
        };
        let (code, file) = source(args.code, args.file.as_deref(), context)?;
        let how = How {
            file: file.map(Text::from),
            current: context.current.clone().into(),
            place: place()?,
            edits: edits.collect(),
            timeout_ms,
            concurrency: args.concurrency.map(NonZeroUsize::get),
        };
        return Ok(Plan { code, how, calls });
    }
    let number = args.code.map(|code| {
        let number = code.to_str().and_then(|code| code.parse().ok());
        number.ok_or_else(|| {
            Error::usage(
                "--fix, --patch, --resume and --fresh are for an earlier script, by its number, as \
                 in: ash eval 3 --fix 'OLD' 'NEW'",
            )
        })
    });
    let kept = match number.transpose()? {
        Some(number) => Kept::load(session, number)?,
        None => Kept::latest(session, &context.current, None)?,
    };
    let mut how = kept.how.clone();
    let code = match &how.file {
        Some(file) if args.patch || !args.fix.is_empty() => {
            let command = ash::text::command_line(&[file.shown().as_ref()]);
            return Err(Error::usage(format!(
                "script {} is in a file: change it there, then: {}",
                kept.number,
                ash(&format!("eval -f {command} --resume"))
            )));
        }
        _ if args.patch => kept::patched(&kept)?,
        _ => kept::fixed(&kept, &args.fix)?,
    };
    let is_elsewhere = how.current.as_path() != context.current;
    how.edits.extend(edits.map(|edit| {
        let is_name = edit.shown().starts_with('@');
        match is_elsewhere && !is_name {
            true => context.current.join(edit.as_path()).into(),
            false => edit,
        }
    }));
    how.timeout_ms = timeout_ms.or(how.timeout_ms);
    let concurrency = args.concurrency.map(NonZeroUsize::get);
    how.concurrency = concurrency.or(how.concurrency);
    if has_aim {
        how.place = place()?;
        how.current = context.current.clone().into();
    }
    let calls = match args.fresh || has_aim {
        true => Vec::new(),
        false => kept.calls(),
    };
    Ok(Plan { code, how, calls })
}

fn names<T>(commands: &[T], name: impl Fn(&T) -> String) -> String {
    let names: Vec<_> = commands.iter().take(MAX_NAMED).map(name).collect();
    match commands.len().saturating_sub(MAX_NAMED) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

fn keep(session: &Session, kind: &str, text: &str) -> String {
    match session.keep(kind, text) {
        Ok(path) => path.display().to_string(),
        Err(error) => format!("nowhere, because of an error: {error}"),
    }
}

fn as_text(
    outcome: eval::Outcome,
    session: &Session,
    kept: Option<&Kept>,
    max: Option<usize>,
) -> Response {
    let mut notes = notes(&outcome, kept);
    let exit = outcome.exit_code();
    let (text, kind) = match outcome.end {
        End::Returned(Some(value)) => {
            if !outcome.console.is_empty() {
                let lines = plural(outcome.console.lines().count(), "line");
                let path = keep(session, "console.log", &outcome.console);
                notes.push(format!("the console has {lines}: {path}"));
            }
            (value + "\n", "result.json")
        }
        _ => (outcome.console, "console.log"),
    };
    if text.is_empty() && exit == 0 && outcome.changed.is_empty() {
        notes.push("the script has returned nothing; `return` a value to see it".to_owned());
    }
    let show = |notes: &[String]| -> String {
        notes.iter().map(|note| format!("[ash] {note}\n")).collect()
    };
    let error = show(&notes);
    let chars = |text: &str| text.chars().count();
    let Some(max) = max.filter(|max| chars(&text) + chars(&error) > *max) else {
        return Response {
            error,
            exit,
            ..Response::said(text)
        };
    };
    let path = keep(session, kind, &text);
    let what = match kind {
        "result.json" => "the result is cut here, so it is no valid JSON; all of it",
        _ => "the console is cut here; all of it",
    };
    notes.push(format!("{what}: {path}"));
    let error: String = cut_to(&show(&notes), max);
    let room = max.saturating_sub(chars(&error) + 1);
    Response {
        error,
        exit,
        ..Response::said(cut_to(&text, room) + "\n")
    }
}

fn cut_to(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn as_json(outcome: eval::Outcome, session: &Session, kept: Option<&Kept>, max: usize) -> Response {
    let exit = outcome.exit_code();
    let mut left = max;
    let mut log = None;
    let mut truncated = outcome.is_console_cut;
    let (result, error) = match outcome.end {
        End::Returned(value) => (value, None),
        End::Failed(error) => (None, Some(error)),
        End::Signal(_) => (None, None),
    };
    let result = result.and_then(|value| {
        let chars = value.chars().count();
        if chars > left {
            truncated = true;
            log = Some(keep(session, "result.json", &value));
            return None;
        }
        left -= chars;
        RawValue::from_string(value).ok()
    });
    let mut console = outcome.console;
    if console.chars().count() > left {
        truncated = true;
        log.get_or_insert_with(|| keep(session, "console.log", &console));
        console = cut_to(&console, left);
    }
    let data = EvalData {
        exit_code: exit,
        result,
        console,
        log,
        stopped: outcome.stopped,
        left: outcome.left,
        script: kept.map(|kept| kept.number),
        reused: outcome.reused,
        unchecked: outcome.unchecked,
        notes: outcome.notes,
    };
    let envelope = Envelope {
        truncated,
        error,
        ..Envelope::new("eval", exit == 0, data)
    };
    Response::json(&envelope, exit)
}
