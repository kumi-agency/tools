mod backend;
mod cli;
mod dialog;
mod failure;
mod handoff;
mod screen;
mod skills;
mod store;

use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use ard::session::Session as Name;
use clap::Parser;
use clap::error::ErrorKind;
use serde_json::{Value, json};

use backend::{Action, Backend, State, Target};
use cli::{Cli, Command};
use failure::{Code, Delivery, Failure};
use handoff::Handoff;
use screen::{Node, Screen, quoted};
use store::Open;

const MAX_CHARS: usize = 6000;
const REJECTED: u8 = 10;
const SETTLE: Duration = Duration::from_millis(2500);
const LATE: Duration = Duration::from_millis(1500);
const READS: u32 = 4;
const PAUSE: Duration = Duration::from_millis(150);

struct Output {
    text: String,
    data: Value,
    next: Option<String>,
    is_truncated: bool,
    failure: Option<Failure>,
    code: u8,
}

impl Output {
    fn new(text: impl Into<String>, data: Value) -> Self {
        Self {
            text: text.into(),
            data,
            next: None,
            is_truncated: false,
            failure: None,
            code: 0,
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let options = args.iter().skip(1).take_while(|arg| *arg != "--");
    let is_json = options.clone().any(|arg| arg == "--json");
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(error) => return explain(&error, &args, is_json),
    };
    let name = cli.command.name();
    match run(&cli) {
        Ok(output) => print(Some(name), output, is_json),
        Err(failure) => print(Some(name), refused(failure), is_json),
    }
}

fn refused(failure: Failure) -> Output {
    Output {
        code: failure.code.exit(),
        next: failure.next.clone(),
        failure: Some(failure),
        ..Output::new("", Value::Null)
    }
}

fn explain(error: &clap::Error, args: &[OsString], is_json: bool) -> ExitCode {
    let words = args.iter().skip(1).filter_map(|arg| arg.to_str());
    let command = words.into_iter().find_map(skills::name_of);
    let text = match error.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            skills::of(command).text
        }
        ErrorKind::DisplayVersion => error.to_string(),
        _ => {
            let text = error.to_string();
            let text = text.trim();
            let text = text.strip_prefix("error: ").unwrap_or(text);
            return print(command, refused(Failure::new(Code::Usage, text)), is_json);
        }
    };
    print(command, Output::new(text, Value::Null), false)
}

fn print(command: Option<&'static str>, output: Output, is_json: bool) -> ExitCode {
    let code = ExitCode::from(output.code);
    if is_json {
        let error = output.failure.as_ref().map(|failure| {
            let delivery = failure.code.delivery();
            json!({
                "code": failure.code,
                "message": failure.message,
                "delivery": delivery,
                "retry": delivery.retry(),
                "backend": failure.backend,
            })
        });
        let whole = json!({
            "schema": 1,
            "ok": output.failure.is_none(),
            "command": command,
            "data": output.data,
            "truncated": output.is_truncated,
            "next": output.next,
            "error": error,
        });
        let _ = writeln!(io::stdout(), "{whole}");
        return code;
    }
    let mut text = output.text;
    if let Some(failure) = &output.failure {
        if !text.is_empty() {
            let _ = io::stdout().write_all(text.as_bytes());
            text.clear();
        }
        let mut lines = format!("error: {}\n", failure.message);
        if let Some(meaning) = meaning(failure.code) {
            lines += &format!("{meaning}\n");
        }
        if let Some(next) = &output.next {
            lines += &format!("next: {next}\n");
        }
        let _ = io::stderr().write_all(lines.as_bytes());
        return code;
    }
    if let Some(next) = &output.next {
        text += &format!("next: {next}\n");
    }
    let _ = io::stdout().write_all(text.as_bytes());
    code
}

fn meaning(code: Code) -> Option<&'static str> {
    Some(match code {
        Code::RefreshView => "nothing was sent to the app",
        Code::NeedsHeaded => {
            "nothing was sent to the app: this needs --headed, which takes the screen from the person, so ask them first"
        }
        Code::CheckEffect | Code::Timeout => {
            "it may have reached the app all the same: look before you do it again"
        }
        _ => return None,
    })
}

fn run(cli: &Cli) -> Result<Output, Failure> {
    match &cli.command {
        Command::Skills { command } => {
            let skill = skills::find(command.as_deref())?;
            let data = json!({"topic": skill.topic, "text": skill.text});
            return Ok(Output::new(skill.text, data));
        }
        Command::AskPerson { id } => {
            dialog::run(id)?;
            return Ok(Output::new("", Value::Null));
        }
        Command::Pass { args } => return answer(args, handoff::State::Passed),
        Command::Reject { args } => return answer(args, handoff::State::Rejected),
        Command::Cancel { id } => {
            let handoff = handoff::close(id, handoff::State::Cancelled, None, "agent")?;
            let text = format!("[aui] handoff {id} is taken back\n");
            return Ok(Output::new(text, json!(handoff)));
        }
        Command::Targets => return list_targets(),
        _ => {}
    }
    let name = Name::of_caller(cli.session.as_deref())?.id;
    if let Command::Wait { id, timeout } = &cli.command {
        return wait(cli, &name, id.as_deref(), *timeout);
    }
    let mut open = Open::new(&name)?;
    match &cli.command {
        Command::Use { target } => choose(&mut open, target),
        Command::Status => status(&mut open, &name),
        Command::View { find, all } => view(cli, &mut open, find.as_deref(), *all),
        Command::Screen { path } => picture(&open, path),
        Command::Handoff {
            message,
            expires,
            no_dialog,
        } => hand_over(&open, message, *expires, *no_dialog),
        Command::Click { control, headed } => {
            act(cli, &mut open, &Action::Click, Some(*control), *headed)
        }
        Command::Type {
            control,
            text,
            clear,
            headed,
        } => {
            let action = Action::Type {
                text: text_of(text)?,
                clear: *clear,
            };
            act(cli, &mut open, &action, Some(*control), *headed)
        }
        Command::Key { key, headed } => {
            act(cli, &mut open, &Action::Key(key.clone()), None, *headed)
        }
        Command::Scroll {
            direction,
            control,
            amount,
            headed,
        } => {
            let action = Action::Scroll {
                direction: *direction,
                amount: *amount,
            };
            act(cli, &mut open, &action, *control, *headed)
        }
        _ => unreachable!("it is above"),
    }
}

fn text_of(given: &str) -> Result<String, Failure> {
    if given != "-" {
        return Ok(given.to_owned());
    }
    let mut text = String::new();
    let read = io::stdin().read_to_string(&mut text);
    read.map_err(failure::io("read the text from standard input"))?;
    Ok(text)
}

fn everything() -> (Vec<Target>, Vec<(&'static str, Failure)>) {
    let mut targets = Vec::new();
    let mut missing = Vec::new();
    thread::scope(|scope| {
        let lists: Vec<_> = (0..backend::all().len())
            .map(|index| {
                scope.spawn(move || {
                    let one = backend::all().swap_remove(index);
                    (one.program().name, one.targets())
                })
            })
            .collect();
        for list in lists {
            match list.join() {
                Ok((_, Ok(found))) => targets.extend(found),
                Ok((name, Err(failure))) => missing.push((name, failure)),
                Err(_) => {}
            }
        }
    });
    (targets, missing)
}

fn lines_of(targets: &[Target]) -> String {
    let lines = targets.iter().map(|target| target.text() + "\n");
    lines.collect()
}

fn reasons(missing: &[(&str, Failure)]) -> String {
    let lines = missing.iter().map(|(name, failure)| {
        let next = failure.next.as_ref();
        let next = next.map_or_else(String::new, |next| format!(" ({next})"));
        format!("{name}: {}{next}\n", failure.message)
    });
    lines.collect()
}

fn list_targets() -> Result<Output, Failure> {
    let (targets, missing) = everything();
    let problems: Vec<Value> = missing
        .iter()
        .map(|(name, failure)| json!({"program": name, "code": failure.code, "message": failure.message}))
        .collect();
    let data = json!({"targets": targets, "missing": problems});
    if targets.is_empty() {
        let message = match missing.is_empty() {
            true => "there is no window, and no simulator or device is running".to_owned(),
            false => format!("nothing was found\n{}", reasons(&missing).trim_end()),
        };
        return Ok(Output {
            data,
            ..refused(Failure::new(Code::Unavailable, message))
        });
    }
    let text = format!("[aui] targets\n{}{}", lines_of(&targets), reasons(&missing));
    Ok(Output {
        next: Some("aui use TARGET".to_owned()),
        ..Output::new(text, data)
    })
}

fn choose(open: &mut Open, wanted: &str) -> Result<Output, Failure> {
    let (targets, missing) = everything();
    let low = wanted.to_lowercase();
    let is = |target: &&Target| target.id == wanted || target.own_id() == wanted;
    let named = |target: &&Target| target.name.to_lowercase() == low;
    let like = |target: &&Target| {
        target.name.to_lowercase().contains(&low) || target.title.to_lowercase().contains(&low)
    };
    let mut found: Vec<&Target> = targets.iter().filter(is).collect();
    if found.is_empty() {
        found = targets.iter().filter(named).collect();
    }
    if found.is_empty() {
        found = targets.iter().filter(like).collect();
    }
    let target = match found[..] {
        [one] => one.clone(),
        [] => {
            let message = format!(
                "no target is called '{wanted}'\n{}",
                reasons(&missing).trim_end()
            );
            let failure = Failure::new(Code::ChooseTarget, message.trim_end());
            return Err(failure.next("aui targets"));
        }
        _ => {
            let found: Vec<Target> = found.into_iter().cloned().collect();
            let message = format!(
                "several targets are called '{wanted}', so name one by its ID:\n{}",
                lines_of(&found).trim_end()
            );
            return Err(Failure::new(Code::ChooseTarget, message).next("aui use ID"));
        }
    };
    if open.session.target.as_ref().map(|old| &old.id) != Some(&target.id) {
        open.session.screen = None;
    }
    open.session.target = Some(target.clone());
    open.save()?;
    if let Ok(folder) = store::folder_for("sessions") {
        store::forget_old(&folder);
    }
    Ok(Output {
        next: Some("aui view".to_owned()),
        ..Output::new(
            format!("[aui] target is {}\n", target.text()),
            json!({"target": target}),
        )
    })
}

fn state_line(one: &dyn Backend, state: &Result<State, Failure>) -> String {
    let program = one.program();
    match state {
        Ok(state) => {
            let mut parts = vec![state.version.clone()];
            if !state.is_tested {
                parts.push(format!("not tested, only {} is", program.tested));
            }
            parts.extend(
                state
                    .access
                    .iter()
                    .map(|(name, state)| format!("{name} {state}")),
            );
            format!("{}: {}\n", program.name, parts.join(", "))
        }
        Err(failure) => reasons(&[(program.name, failure.clone())]),
    }
}

fn since(ms: u64) -> String {
    let seconds = store::now_ms().saturating_sub(ms) / 1000;
    match seconds {
        0..=119 => format!("{seconds}s"),
        120..=7199 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}

fn status(open: &mut Open, name: &str) -> Result<Output, Failure> {
    let mut text = format!("[aui] session {name}\n");
    let target = open.session.target.clone();
    let mut reads = Value::Null;
    match &target {
        Some(target) => {
            text += &format!("target: {}\n", target.text());
            let screen = backend::of(target).and_then(|backend| backend.read(target));
            match screen {
                Ok(screen) => {
                    let controls = screen.nodes.iter().filter(|node| node.is_control).count();
                    text += &format!("reads: yes, {controls} controls\n");
                    reads = json!({"ok": true, "controls": controls});
                }
                Err(failure) => {
                    text += &format!("reads: NO, {}\n", failure.message);
                    reads = json!({"ok": false, "code": failure.code, "message": failure.message});
                }
            }
        }
        None => text += "target: none, choose one with 'aui use'\n",
    }
    let waiting = handoff::waiting()?;
    for one in &waiting {
        text += &format!(
            "handoff: {} waits for a person since {}, about {}: {}\n",
            one.id,
            since(one.asked_ms),
            one.target.text(),
            quoted(&one.message)
        );
    }
    let mut programs = Vec::new();
    for one in backend::all() {
        let state = one.state();
        text += &state_line(one.as_ref(), &state);
        programs.push(match &state {
            Ok(state) => json!({"program": one.program().name, "ok": true, "state": state}),
            Err(failure) => json!({
                "program": one.program().name, "ok": false,
                "code": failure.code, "message": failure.message, "next": failure.next
            }),
        });
    }
    let data = json!({
        "session": name, "target": target, "reads": reads,
        "handoffs": waiting, "programs": programs
    });
    Ok(Output::new(text, data))
}

fn keep(open: &mut Open, mut screen: Screen) -> Result<Screen, Failure> {
    let session = &mut open.session;
    screen.number(session.screen.as_ref(), &mut session.last_number);
    if let Some(target) = session.target.as_mut().filter(|target| target.is_desktop()) {
        target.title.clone_from(&screen.title);
    }
    session.screen = Some(screen.clone());
    open.save()?;
    Ok(screen)
}

fn body(cli: &Cli, screen: &Screen, find: Option<&str>, all: bool) -> (String, bool) {
    let max = cli.max_chars.map_or(MAX_CHARS, NonZeroUsize::get);
    let outline = screen.outline(all, find, max);
    let mut text = outline.text;
    if !screen.is_complete {
        text += "INCOMPLETE: not everything could be read in time or is on the screen, so what is missing here may still exist\n";
    }
    for note in &screen.notes {
        text += &format!("note: {note}\n");
    }
    if outline.left > 0 {
        text += &format!(
            "{} more lines, {} of them controls: aui view --find TEXT, or --max-chars {}\n",
            outline.left,
            outline.left_controls,
            max * 4
        );
    }
    if outline.hidden > 0 {
        text += &format!(
            "{} more are out of sight: scroll, or aui view --all\n",
            outline.hidden
        );
    }
    (text, outline.left > 0)
}

fn view_of(screen: &Screen) -> Value {
    let nodes = screen.nodes.iter().map(|node| {
        json!({
            "ref": node.number.map(|number| format!("e{number}")),
            "role": node.role,
            "label": node.label,
            "value": (!screen::is_secret(&node.states, &node.role)).then_some(&node.value),
            "id": node.id,
            "states": node.states,
            "part": node.part,
            "depth": node.depth,
            "offscreen": node.is_offscreen,
        })
    });
    json!({
        "app": screen.app,
        "title": screen.title,
        "complete": screen.is_complete,
        "notes": screen.notes,
        "nodes": nodes.collect::<Vec<Value>>(),
    })
}

fn headline(target: &Target, screen: &Screen) -> String {
    format!(
        "[aui] {} {} {}\n",
        target.id,
        quoted(&screen.app),
        quoted(&screen.title)
    )
}

fn view(cli: &Cli, open: &mut Open, find: Option<&str>, all: bool) -> Result<Output, Failure> {
    let target = open.target()?;
    let screen = backend::of(&target)?.read(&target)?;
    let screen = keep(open, screen)?;
    let (text, is_truncated) = body(cli, &screen, find, all);
    Ok(Output {
        is_truncated,
        ..Output::new(
            headline(&target, &screen) + &text,
            json!({"target": target, "screen": view_of(&screen)}),
        )
    })
}

fn picture(open: &Open, path: &Path) -> Result<Output, Failure> {
    let target = open.target()?;
    let path = std::path::absolute(path).map_err(failure::io("use this path"))?;
    backend::of(&target)?.picture(&target, &path)?;
    let size = std::fs::metadata(&path).map_or(0, |data| data.len());
    if size == 0 {
        let message = "no picture was written";
        return Err(Failure::new(Code::Unavailable, message));
    }
    let text = format!("[aui] {} ({} KB)\n", path.display(), size.div_ceil(1024));
    Ok(Output::new(text, json!({"path": path, "bytes": size})))
}

fn settled(
    backend: &dyn Backend,
    target: &Target,
    before: Option<&Screen>,
) -> Result<(Screen, bool), Failure> {
    let start = Instant::now();
    let is_late = |screen: &Screen| {
        start.elapsed() < LATE && before.is_some_and(|before| before.looks_like(screen))
    };
    thread::sleep(PAUSE);
    let mut screen = backend.read(target)?;
    let mut reads = 1;
    while start.elapsed() < SETTLE || reads < READS {
        reads += 1;
        thread::sleep(PAUSE);
        let next = backend.read(target)?;
        let is_same = next.looks_like(&screen);
        screen = next;
        if is_same && !is_late(&screen) {
            return Ok((screen, true));
        }
    }
    Ok((screen, false))
}

fn known(open: &Open, control: u32) -> Result<Node, Failure> {
    let node = open
        .session
        .screen
        .as_ref()
        .and_then(|screen| screen.find(control));
    node.cloned().ok_or_else(|| {
        let message = format!("e{control} is not in the latest output of this session");
        Failure::new(Code::RefreshView, message).next("aui view")
    })
}

fn act(
    cli: &Cli,
    open: &mut Open,
    action: &Action,
    control: Option<u32>,
    is_headed: bool,
) -> Result<Output, Failure> {
    let target = open.target()?;
    if let Some(handoff) = handoff::waiting_for(&target)? {
        return Err(handoff::busy(&handoff));
    }
    let node = control.map(|control| known(open, control)).transpose()?;
    let backend = backend::of(&target)?;
    let before = open.session.screen.clone();
    let what = match (action, control) {
        (Action::Key(key), _) => key.clone(),
        (Action::Scroll { direction, .. }, None) => direction.name().to_owned(),
        (Action::Scroll { direction, .. }, Some(control)) => {
            format!("{} e{control}", direction.name())
        }
        (_, control) => control.map_or_else(String::new, |control| format!("e{control}")),
    };
    let delivery = backend.act(&target, action, node.as_ref(), is_headed)?;
    let head = format!("[aui] {} {what}: {}", cli.command.name(), delivery.name());
    let (screen, is_still) = match settled(backend.as_ref(), &target, before.as_ref()) {
        Ok(read) => read,
        Err(failure) => return Ok(unseen(open, &head, delivery, &failure)),
    };
    let screen = keep(open, screen)?;
    let mut text = head;
    let changes = before
        .as_ref()
        .and_then(|before| screen.changes_since(before));
    let mut is_truncated = false;
    let restless = match is_still {
        true => "",
        false => ", and the screen still changes",
    };
    match &changes {
        Some(changes) if changes.is_empty() => {
            text += &format!(", nothing visible has changed{restless}\n");
        }
        Some(changes) => text += &format!("{restless}\n{}\n", changes.join("\n")),
        None => {
            let shown = body(cli, &screen, None, false);
            is_truncated = shown.1;
            text += &format!(", the screen is another one{restless}\n");
            text += &headline(&target, &screen);
            text += &shown.0;
        }
    }
    if !screen.is_complete {
        text += "INCOMPLETE: the screen could not be read as a whole\n";
    }
    let data = json!({
        "delivery": delivery,
        "retry": delivery.retry(),
        "settled": is_still,
        "changes": changes,
        "screen": changes.is_none().then(|| view_of(&screen)),
    });
    Ok(Output {
        is_truncated,
        ..Output::new(text, data)
    })
}

fn unseen(open: &mut Open, head: &str, delivery: Delivery, failure: &Failure) -> Output {
    open.session.screen = None;
    let _ = open.save();
    let text = format!(
        "{head}, but the target cannot be read any more: {}\n",
        failure.message
    );
    let data = json!({
        "delivery": delivery, "retry": delivery.retry(), "settled": false,
        "changes": null, "unreadable": failure.message
    });
    Output {
        next: Some("aui targets".to_owned()),
        ..Output::new(text, data)
    }
}

fn hand_over(
    open: &Open,
    message: &str,
    expires: Duration,
    no_dialog: bool,
) -> Result<Output, Failure> {
    let target = open.target()?;
    if message.trim().is_empty() {
        return Err(Failure::new(
            Code::Usage,
            "say what the person should check",
        ));
    }
    let handoff = handoff::ask(target, message.trim().to_owned(), expires)?;
    let id = &handoff.id;
    let has_dialog = !no_dialog && dialog::is_possible() && dialog::start(&handoff);
    let place = match has_dialog {
        true => "in the dialog on this Mac, or in a terminal here",
        false => "in a terminal here",
    };
    let text = format!(
        "[aui] handoff {id} waits for a person\n\
         asked: {}\n\
         answer: {place}: aui pass {id}, or aui reject {id} 'what is wrong'\n\
         until then, nothing can be clicked or typed in {}\n",
        quoted(&handoff.message),
        handoff.target.id
    );
    Ok(Output {
        next: Some(format!("aui wait {id}")),
        ..Output::new(text, json!({"handoff": handoff, "dialog": has_dialog}))
    })
}

fn answer(args: &[String], state: handoff::State) -> Result<Output, Failure> {
    if !io::stdin().is_terminal() {
        let message = "only a person can answer, in a terminal of their own or in the dialog; an agent must not";
        return Err(Failure::new(Code::Usage, message).next("aui wait"));
    }
    let (id, comment) = match args {
        [id, comment] => (Some(id), Some(comment)),
        [one] if handoff::is_id(one) => (Some(one), None),
        [one] => (None, Some(one)),
        _ => (None, None),
    };
    let id = match id {
        Some(id) => id.clone(),
        None => {
            let waiting = handoff::waiting()?;
            match &waiting[..] {
                [one] => one.id.clone(),
                [] => {
                    let message = "no handoff waits for an answer";
                    return Err(Failure::new(Code::HandoffClosed, message));
                }
                several => {
                    let lines = several.iter().map(line_of_handoff);
                    let lines: Vec<String> = lines.collect();
                    let message =
                        format!("several handoffs wait, so name one:\n{}", lines.join("\n"));
                    return Err(Failure::new(Code::Usage, message));
                }
            }
        }
    };
    let handoff = handoff::close(&id, state, comment.cloned(), "terminal")?;
    let text = format!(
        "[aui] handoff {id} {}: {}\n",
        handoff.state.name(),
        quoted(&handoff.message)
    );
    Ok(Output::new(text, json!(handoff)))
}

fn line_of_handoff(handoff: &Handoff) -> String {
    format!(
        "{} {}: {}",
        handoff.id,
        handoff.target.text(),
        quoted(&handoff.message)
    )
}

fn wait(cli: &Cli, name: &str, id: Option<&str>, limit: Duration) -> Result<Output, Failure> {
    let target = Open::new(name)?.session.target;
    let id = match id {
        Some(id) => id.to_owned(),
        None => {
            let own = handoff::all()?.into_iter().rev();
            let mut own =
                own.filter(|one| target.as_ref().is_some_and(|own| own.id == one.target.id));
            let latest = own.next().map(|one| one.id);
            latest.ok_or_else(|| {
                let message = "no handoff of this target is known";
                Failure::new(Code::Usage, message).next("aui handoff MESSAGE")
            })?
        }
    };
    let handoff = handoff::wait(&id, limit)?;
    let data = |screen: Value| json!({"handoff": handoff, "screen": screen});
    match handoff.state {
        handoff::State::Waiting => {
            let message = format!(
                "no answer to handoff {id} yet, after {}",
                since(handoff.asked_ms)
            );
            let failure = Failure::new(Code::WaitHuman, message);
            return Ok(Output {
                data: data(Value::Null),
                ..refused(failure.next(format!("aui wait {id}")))
            });
        }
        handoff::State::Cancelled | handoff::State::Expired => {
            let message = format!(
                "handoff {id} was {} without an answer",
                handoff.state.name()
            );
            return Ok(Output {
                data: data(Value::Null),
                ..refused(Failure::new(Code::HandoffClosed, message))
            });
        }
        handoff::State::Passed | handoff::State::Rejected => {}
    }
    let took = handoff
        .closed_ms
        .unwrap_or(0)
        .saturating_sub(handoff.asked_ms)
        / 1000;
    let mut text = format!(
        "[aui] handoff {id}: {} after {took}s, answered in a {}\nasked: {}\n",
        handoff.state.name().to_uppercase(),
        handoff.answered_by.as_deref().unwrap_or("terminal"),
        quoted(&handoff.message)
    );
    if let Some(comment) = &handoff.comment {
        text += &format!(
            "comment: {}\n",
            serde_json::to_string(comment).unwrap_or_default()
        );
    }
    let mut screen = Value::Null;
    if target.is_some_and(|target| target.id == handoff.target.id) {
        text += "the person may have changed the screen; it is now:\n";
        let mut open = Open::new(name)?;
        match view(cli, &mut open, None, false) {
            Ok(now) => {
                text += &now.text;
                screen = now.data["screen"].clone();
            }
            Err(failure) => text += &format!("it cannot be read: {}\n", failure.message),
        }
    }
    Ok(Output {
        code: match handoff.state {
            handoff::State::Rejected => REJECTED,
            _ => 0,
        },
        ..Output::new(text, data(screen))
    })
}
