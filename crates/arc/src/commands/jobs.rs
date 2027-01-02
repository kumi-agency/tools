use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use arc::client::{Errand, How, Peer, connect};
use arc::config::{Choice, Node, Nodes};
use arc::files;
use arc::model::{Envelope, Error, ErrorCode, exit, printable};
use arc::names::{JobName, LogName};
use arc::proto::{Frame, Lost};
use arc::request::{self, Answer, Form, Job, Ready, Reply, Request};
use arc::script::{Content, MAX_SIZE};
use ash::cmdline::Script;
use ash::input::{Input, WITHOUT};
use ash::text::{Text, command_line};
use serde_json::{Value, json};

use super::node::local_home;
use super::report::{Came, DEFAULT_MAX_CHARS, DEFAULT_MAX_TOTAL, One, Report};
use super::several::{GLANCE, Order};
use super::unpushed::{Unpushed, Watch};
use super::{Context, Place, Response, at, find};
use crate::cli::{
    LogArgs, NodesArgs, PlaceArgs, RunArgs, StartArgs, StatusArgs, StopArgs, TotalArgs, WaitArgs,
    parse_job,
};

const DEFAULT_AT_ONCE: usize = 4;
const DEFAULT_DETACH_AFTER: Duration = Duration::from_secs(15);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DEFAULT_WAIT: Duration = Duration::from_secs(110);
pub const DEFAULT_GRACE: Duration = Duration::from_secs(5);
const DEFAULT_READY_WAIT: Duration = Duration::from_secs(30);
const MAX_INPUT: u64 = 8 << 20;
const PROBE: Duration = Duration::from_secs(5);

pub fn run(context: &Context, mut args: RunArgs, has_dashes: bool) -> Result<Response, Error> {
    let choice = choice(&args.nodes, &args.command, &context.rest_of_run)?;
    let there = There::new(context, &args.place)?;
    let script = args.place.script.as_deref();
    let is_script_given = script.is_some_and(|path| path == Path::new("-"));
    args.place.script = there.script.clone();
    let form = form(args.command, args.place, has_dashes, "arc run -n NODE")?;
    let nodes = Nodes::load()?.choose(&choice)?;
    let input = input_of(&form)?;
    let job = NewJob {
        name: None,
        there,
        ready: None,
        input: content_of_input(input)?,
        form,
        time_limit: Some(args.timeout.unwrap_or(DEFAULT_TIMEOUT)).filter(|limit| !limit.is_zero()),
        allows_failures: args.allow_failures,
    };
    let on = On {
        nodes,
        at_once: args
            .nodes
            .at_once
            .map_or(DEFAULT_AT_ONCE, |count| count.get()),
        fails_fast: args.nodes.fail_fast,
        wait: args.detach_after.unwrap_or(DEFAULT_DETACH_AFTER),
    };
    let max_total = max_total(&args.total);
    let needs_input = is_script_given || job.input.is_some();
    let (all, unpushed) = launch(context, on, job, Some(max_total))?;
    note_late(context, input);
    let report = Report {
        context,
        command: "run",
        noun: "node",
        is_raw: args.raw,
        max_total,
        skips_offline: args.nodes.skip_offline,
        shows_command: false,
        needs_input,
        unpushed,
        again: &|nodes| {
            let nodes = nodes.iter().flat_map(|node| ["-n", node]);
            let words = ["arc", "run"].into_iter().chain(nodes).map(str::to_owned);
            words.chain(context.rest_of_run.clone()).collect()
        },
    };
    report.print(all)
}

fn choice(args: &NodesArgs, command: &[OsString], words: &[String]) -> Result<Choice, Error> {
    if args.all {
        return Ok(Choice::All);
    }
    if !args.tag.is_empty() {
        return Ok(Choice::Tags(args.tag.clone()));
    }
    match args.node.is_empty() {
        true => Err(which_node(command, words)?),
        false => Ok(Choice::Names(args.node.clone())),
    }
}

fn max_total(args: &TotalArgs) -> usize {
    args.max_total_chars
        .map_or(DEFAULT_MAX_TOTAL, |max| max.get())
}

fn which_node(command: &[OsString], words: &[String]) -> Result<Error, Error> {
    let nodes = Nodes::load()?;
    if let [first, _, ..] = command
        && let Some(first) = first.to_str()
        && let node = first.strip_prefix('@').unwrap_or(first)
        && nodes.nodes.contains_key(node)
        && let Some(at) = words.iter().position(|word| word == first)
    {
        let start = ["arc", "run", "-n", node].map(str::to_owned);
        let command = [&start[..], &words[..at], &words[at + 1..]].concat();
        let command = ash::text::command_line(&command);
        return Ok(Error::usage(format!(
            "name the node with -n\nuse: {command}"
        )));
    }
    let names: Vec<&str> = nodes.nodes.keys().map(String::as_str).collect();
    let all = if names.len() > 1 {
        "\nfor all of them: --all"
    } else {
        ""
    };
    Ok(Error::usage(match names.is_empty() {
        true => "there are no nodes yet; to add one: arc node add NAME USER@HOST".to_owned(),
        false => format!("name the node with -n; there is {}{all}", names.join(", ")),
    }))
}

pub struct NewJob {
    name: Option<String>,
    there: There,
    form: Form,
    input: Option<Content>,
    ready: Option<Ready>,
    time_limit: Option<Duration>,
    allows_failures: bool,
}

impl NewJob {
    pub fn new(there: There, form: Form, time_limit: Duration) -> Self {
        Self {
            name: None,
            there,
            form,
            input: None,
            ready: None,
            time_limit: Some(time_limit),
            allows_failures: false,
        }
    }
}

pub struct On {
    pub nodes: Vec<(String, Node)>,
    pub at_once: usize,
    pub fails_fast: bool,
    pub wait: Duration,
}

#[derive(Default)]
pub struct There {
    given: Option<String>,
    dir: Place,
    env_files: Vec<String>,
    names: Vec<String>,
    script: Option<PathBuf>,
    is_any_source: bool,
}

impl There {
    fn new(context: &Context, args: &PlaceArgs) -> Result<Self, Error> {
        let given = args.dir.clone().map(OsString::into_string).transpose();
        let given = given.map_err(|_| Error::usage("the directory is not valid Unicode"))?;
        let dir = context.place(given.as_deref().unwrap_or_default())?;
        let mut names: Vec<String> = dir.name.iter().cloned().collect();
        let mut env_files = Vec::new();
        for path in &args.env_files {
            let odd = || Error::usage("a path of --env-file is not valid Unicode");
            let file = context.place(path.to_str().ok_or_else(odd)?)?;
            env_files.push(file.path);
            names.extend(file.name);
        }
        let script = args.script.as_ref().map(|path| context.local(path));
        Ok(Self {
            given,
            dir,
            env_files,
            names,
            script: script.transpose()?,
            is_any_source: args.any_source,
        })
    }
}

fn form(
    command: Vec<OsString>,
    place: PlaceArgs,
    has_dashes: bool,
    call: &str,
) -> Result<Form, Error> {
    let text = |given: OsString| {
        let text = given.into_string();
        text.map_err(|_| Error::usage("the command is not valid Unicode"))
    };
    if let Some(shell) = place.shell {
        return Ok(Form::Shell(text(shell)?));
    }
    let words: Vec<Text> = command.into_iter().map(Text).collect();
    if let Some(path) = place.script {
        return Ok(Form::Script(read_script(&path, words)?));
    }
    if let [line] = &words[..]
        && !has_dashes
    {
        let line = text(line.0.clone())?;
        if let Err(problem) = Script::parse(&line) {
            let use_shell = command_line(&["--shell", &line]);
            let message = format!(
                "{}\nto let the shell of the node run it: {call} {use_shell}",
                problem.to_string().replace("ash", "arc")
            );
            return Err(Error::new(ErrorCode::UnsupportedSyntax, message));
        }
        return Ok(Form::Line(line));
    }
    match Script::from_argv(&words) {
        Some(_) => Ok(Form::Program(words)),
        None => Err(Error::usage(format!(
            "there is no command to run\nuse: {call} -- PROGRAM [ARGUMENT]..."
        ))),
    }
}

fn input_of(form: &Form) -> Result<Input, Error> {
    let script = match form {
        Form::Program(words) => Script::from_argv(words),
        Form::Line(line) => Script::parse(line).ok(),
        Form::Shell(text) => Some(Script::from_shell(&Text(text.into()))),
        Form::Script(_) => None,
    };
    match Input::of_call(script.as_ref(), true) {
        Input::Unclear => Err(Error::usage(format!(
            "the command reads an input, but the one that is there belongs to a program around this \
             call, or is what its shell reads commands from\nput a heredoc, '<' or '|' at this very \
             call\n{WITHOUT}"
        ))),
        input => Ok(input),
    }
}

fn content_of_input(input: Input) -> Result<Option<Content>, Error> {
    if !input.is_given() {
        return Ok(None);
    }
    let mut content = Vec::new();
    let mut given = io::stdin().lock().take(MAX_INPUT + 1);
    let read = given.read_to_end(&mut content);
    read.map_err(|error| Error::io(format!("cannot read the input of arc: {error}")))?;
    if content.len() as u64 > MAX_INPUT {
        return Err(Error::usage(
            "the input is larger than 8 MB\ncopy it to the node with arc push, and read it there, \
             as in: arc run -n NODE 'CMD < FILE'",
        ));
    }
    Ok((!content.is_empty()).then(|| content.into()))
}

fn note_late(context: &Context, input: Input) {
    if input == Input::LeftOut {
        context.note("the input of what is around this call, such as a loop, was left alone");
    } else if input.came_late() {
        context.note("an input came only after the start, and the command did not get it");
    }
}

fn read_script(path: &Path, args: Vec<Text>) -> Result<arc::script::Script, Error> {
    let is_input = path == Path::new("-");
    let read = match is_input {
        true => {
            let mut content = Vec::new();
            let mut input = io::stdin().lock().take(MAX_SIZE as u64 + 1);
            input.read_to_end(&mut content).map(|_| content)
        }
        false => fs::read(path),
    };
    let content = read.map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            let message = format!("no such file here: {}", path.display());
            Error::new(ErrorCode::NotFound, message)
        }
        _ => files::cannot_use(path, &error),
    })?;
    let name = path.file_name().filter(|_| !is_input);
    arc::script::Script::new(name, content, args)
}

pub fn launch(
    context: &Context,
    on: On,
    job: NewJob,
    max_total: Option<usize>,
) -> Result<(Vec<One>, Vec<Unpushed>), Error> {
    let there = &job.there;
    let dir = there.given.as_ref().map(|_| there.dir.path.clone());
    let watch = match there.is_any_source {
        true => Watch::default(),
        false => Watch::start(context, &on.nodes, &there.dir, there.script.as_deref()),
    };
    let request = |name: &str, node: &Node, id: String| {
        if node.platform.is_windows() && !job.form.is_unicode() {
            let message = "a word of the command is not valid Unicode, which Windows cannot take";
            return Err(Error::usage(message));
        }
        Ok(request::Run {
            context: request::Context {
                names: there.names.clone(),
                ..limited(context.request(name, node)?, max_total)
            },
            request: id,
            name: job.name.clone(),
            dir: dir.clone(),
            form: job.form.clone(),
            input: job.input.clone(),
            env: node.env.clone(),
            env_files: there.env_files.clone(),
            ready: job.ready.clone(),
            time_limit_ms: job.time_limit.map(|limit| limit.as_millis() as u64),
            wait_ms: 0,
            origins: watch.origins.get(name).cloned().unwrap_or_default(),
            allows_failures: job.allows_failures,
        })
    };
    let order = Order {
        nodes: on.nodes,
        at_once: on.at_once,
        fails_fast: on.fails_fast,
        request: &request,
        wait: on.wait,
    };
    let mut all = order.carry_out(context)?;
    for one in &mut all {
        if let Came::Refused(error) = &mut one.came {
            *error = hint_at_home(&one.node, dir.as_deref(), error.clone());
            hint_at_push(context, &one.node, &there.dir, error);
        }
    }
    let unpushed = watch.finish(&all);
    Ok((all, unpushed))
}

fn limited(context: request::Context, max_total: Option<usize>) -> request::Context {
    let max = context.max_chars.unwrap_or(DEFAULT_MAX_CHARS);
    let max = max_total.filter(|total| *total < max);
    request::Context {
        max_chars: max.or(context.max_chars),
        ..context
    }
}

fn hint_at_home(name: &str, dir: Option<&str>, error: Error) -> Error {
    let local = dir.and_then(local_home);
    match (error.code, local) {
        (ErrorCode::Directory, Some(rest)) => {
            let dir = command_line(&[format!("~/{rest}")]);
            let message = format!(
                "{error}\nyour shell has put the home directory of this machine there; to use that \
                 of {name}: -C {dir}"
            );
            Error::new(error.code, message)
        }
        _ => error,
    }
}

fn hint_at_push(context: &Context, node: &str, place: &Place, error: &mut Error) {
    let (Some(name), Some(dir)) = (&place.name, &place.named) else {
        return;
    };
    if error.code != ErrorCode::Directory {
        return;
    }
    let from = match name == "@" {
        true => command_line(&[dir]),
        false => name.clone(),
    };
    let push = context.command(&format!("push {from} {node}:{name}"));
    error.message += &format!("\nto push {} there: {push}", dir.display());
}

pub fn start(context: &Context, mut args: StartArgs, has_dashes: bool) -> Result<Response, Error> {
    let (node, name) = args.job;
    let call = format!("arc start {node}:{name}");
    let ready = Ready {
        port: args.wait_port,
        http: args.wait_http,
        pattern: args.wait_pattern,
    };
    let ready = Some(ready).filter(|ready| *ready != Ready::default());
    let has_condition = ready.is_some();
    if args.wait_timeout.is_some() && !has_condition {
        let message = "--wait-timeout needs --wait-port, --wait-http or --wait-pattern";
        return Err(Error::usage(message));
    }
    let wait = match has_condition {
        true => args.wait_timeout.unwrap_or(DEFAULT_READY_WAIT),
        false => GLANCE,
    };
    let on = On {
        nodes: Nodes::load()?.choose(&Choice::Names(vec![node]))?,
        at_once: 1,
        fails_fast: false,
        wait,
    };
    let there = There::new(context, &args.place)?;
    args.place.script = there.script.clone();
    let form = form(args.command, args.place, has_dashes, &call)?;
    let input = input_of(&form)?;
    let job = NewJob {
        name: Some(name),
        there,
        ready,
        input: content_of_input(input)?,
        form,
        time_limit: args.timeout.filter(|limit| !limit.is_zero()),
        allows_failures: false,
    };
    let (all, unpushed) = launch(context, on, job, None)?;
    note_late(context, input);
    let report = Report {
        context,
        command: "start",
        noun: "node",
        is_raw: false,
        max_total: usize::MAX,
        skips_offline: false,
        shows_command: false,
        needs_input: false,
        unpushed,
        again: &|_| Vec::new(),
    };
    report.print(all)
}

pub fn wait(context: &Context, args: WaitArgs) -> Result<Response, Error> {
    let jobs: Vec<JobName> = match args.request {
        Some(request) => match &args.jobs[..] {
            [node] => vec![JobName {
                node: node.clone(),
                job: Job::Request(request),
            }],
            _ => {
                return Err(Error::usage(
                    "--request needs one node: arc wait NODE --request ID",
                ));
            }
        },
        None => args
            .jobs
            .iter()
            .map(|job| parse_job(job))
            .collect::<Result<_, _>>()?,
    };
    let limit = args.timeout.unwrap_or(DEFAULT_WAIT);
    let limit = Some(limit).filter(|limit| !limit.is_zero());
    let max_total = max_total(&args.total);
    let nodes = Nodes::load()?;
    for job in &jobs {
        nodes.find(&job.node)?;
    }
    let ask = |job: &JobName| -> Result<One, Error> {
        let node = nodes.find(&job.node)?;
        let base = limited(context.request(&job.node, node)?, Some(max_total));
        let errand = Errand {
            peer: Peer {
                name: &job.node,
                node,
            },
            request: &|passed: Duration| {
                Request::Wait(request::Wait {
                    context: base.clone(),
                    job: job.job.clone(),
                    limit_ms: limit.map(|limit| limit.saturating_sub(passed).as_millis() as u64),
                    shows_command: true,
                })
            },
            starts_jobs: false,
            may_start: &|| true,
            on_start: &|_| {},
            on_note: &|note| context.note(note),
        };
        Ok(One {
            node: job.node.clone(),
            peer: node.clone(),
            label: job.shown(),
            job: Some(job.job.clone()),
            came: Came::of(errand.run(), String::new),
            notes: Vec::new(),
        })
    };
    let all: Vec<Result<One, Error>> = thread::scope(|scope| {
        let threads: Vec<_> = jobs.iter().map(|job| scope.spawn(|| ask(job))).collect();
        let results = threads.into_iter().map(|thread| thread.join());
        results.map(|result| result.expect("no panic")).collect()
    });
    let report = Report {
        context,
        command: "wait",
        noun: "job",
        is_raw: args.raw,
        max_total,
        skips_offline: false,
        shows_command: true,
        needs_input: false,
        unpushed: Vec::new(),
        again: &|jobs| {
            let words = context.words().into_iter().chain(["wait".to_owned()]);
            words
                .chain(jobs.iter().map(|job| (*job).to_owned()))
                .collect()
        },
    };
    report.print(all.into_iter().collect::<Result<_, _>>()?)
}

pub fn log(context: &Context, args: LogArgs) -> Result<Response, Error> {
    let LogName { job, lines } = args.log;
    let tail = args.tail.map(|count| request::Lines::Last(count.get()));
    if lines.is_some() && tail.is_some() {
        return Err(Error::usage("give either a range of lines or --tail"));
    }
    let lines = lines.or(tail);
    if args.raw {
        raw(context, &job, lines)?;
        return Ok(Response::said(String::new()));
    }
    let answer = ask(context, &job.node, |context| {
        Request::Log(request::Log {
            context,
            job: job.job.clone(),
            lines,
            is_raw: false,
        })
    })?;
    Ok(respond(context, "log", answer))
}

pub fn raw(context: &Context, job: &JobName, lines: Option<request::Lines>) -> Result<u8, Error> {
    let node = find(&job.node)?;
    let at = at(&job.node);
    let mut connection = context
        .connect(&job.node, &node, How::default())
        .map_err(&at)?;
    let request = Request::Log(request::Log {
        context: context.request(&job.node, &node)?,
        job: job.job.clone(),
        lines,
        is_raw: true,
    });
    connection.send(&request).map_err(&at)?;
    let mut out = io::stdout().lock();
    let mut last = b'\n';
    loop {
        match connection.from.next(None) {
            Ok(Frame::Data(piece)) => {
                last = *piece.last().unwrap_or(&last);
                if out.write_all(&piece).is_err() {
                    return Ok(last);
                }
            }
            Ok(Frame::Json(reply)) => {
                return match serde_json::from_slice(&reply) {
                    Ok(Reply::Answer(_)) => Ok(last),
                    Ok(Reply::Refused(error)) => Err(at(error)),
                    _ => Err(at(connection.why(Lost::Broken))),
                };
            }
            Ok(Frame::Alive) => {}
            Err(lost) => return Err(at(connection.why(lost))),
        }
    }
}

fn ask(
    context: &Context,
    name: &str,
    request: impl FnOnce(request::Context) -> Request,
) -> Result<Answer, Error> {
    let node = find(name)?;
    let answer = || {
        let mut connection = context.connect(name, &node, How::default())?;
        match connection.ask(&request(context.request(name, &node)?))? {
            Reply::Answer(answer) => Ok(answer),
            _ => Err(connection.why(Lost::Broken)),
        }
    };
    answer().map_err(at(name))
}

fn respond(context: &Context, command: &'static str, answer: Answer) -> Response {
    let exit = answer.exit;
    if !context.is_json {
        return Response {
            exit,
            ..Response::said(printable(&answer.text))
        };
    }
    let mut envelope = Envelope::new(command, exit == 0, answer.data);
    envelope.truncated = answer.is_truncated;
    envelope.next = answer.next;
    Response::json(&envelope, exit)
}

pub fn stop(context: &Context, args: StopArgs) -> Result<Response, Error> {
    let grace = args.grace.unwrap_or(DEFAULT_GRACE);
    let mut wanted: Vec<(String, Vec<Job>)> = Vec::new();
    for given in &args.jobs {
        let (node, job) = match args.all {
            true => {
                if given.contains(['#', ':']) {
                    let message = "--all needs only the node, as in: arc stop linux --all";
                    return Err(Error::usage(message));
                }
                (given.clone(), None)
            }
            false if !given.contains(['#', ':']) => {
                return Err(Error::usage(format!(
                    "'{given}' names no job, such as {given}#12\nto stop every job of this session \
                     there: {}",
                    context.command(&format!("stop {given} --all"))
                )));
            }
            false => {
                let JobName { node, job } = parse_job(given)?;
                (node, Some(job))
            }
        };
        match wanted.iter_mut().find(|(name, _)| *name == node) {
            Some((_, jobs)) => jobs.extend(job),
            None => wanted.push((node, job.into_iter().collect())),
        }
    }
    let nodes = Nodes::load()?;
    for (node, _) in &wanted {
        nodes.find(node)?;
    }
    let ask = |node: &str, jobs: &[Job]| {
        ask(context, node, |context| {
            Request::Stop(request::Stop {
                context,
                jobs: jobs.to_vec(),
                grace_ms: grace.as_millis() as u64,
                is_forced: args.force,
            })
        })
    };
    let answers: Vec<Result<Answer, Error>> = thread::scope(|scope| {
        let threads: Vec<_> = wanted
            .iter()
            .map(|(node, jobs)| scope.spawn(|| ask(node, jobs)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join());
        results.map(|result| result.expect("no panic")).collect()
    });
    let mut text = String::new();
    let mut stopped = Vec::new();
    let mut errors = Vec::new();
    let is_single = wanted.len() == 1;
    for ((node, _), answer) in wanted.iter().zip(answers) {
        match answer {
            Ok(answer) => {
                text += &printable(&answer.text);
                if let Value::Array(jobs) = answer.data {
                    stopped.extend(jobs);
                }
            }
            Err(error) if is_single => return Err(error),
            Err(error) => {
                let message = printable(&error.message).replace('\n', "\n  ");
                text += &format!("[arc] nothing was stopped on {message}\n");
                errors.push(json!({ "node": node, "error": error }));
            }
        }
    }
    let is_ok = errors.is_empty();
    let mut data = json!({ "jobs": stopped });
    if !is_ok {
        data["errors"] = json!(errors);
    }
    let response = context.respond_with("stop", is_ok, data, text);
    Ok(Response {
        exit: if is_ok { 0 } else { exit::FAILURE },
        ..response
    })
}

pub fn status(context: &Context, args: StatusArgs) -> Result<Response, Error> {
    if let Some(job) = args.what.as_ref().filter(|what| what.contains(['#', ':'])) {
        let job = parse_job(job)?;
        let answer = ask(context, &job.node, |context| {
            Request::Status(request::Status {
                context,
                job: Some(job.job.clone()),
                has_all_sessions: true,
            })
        })?;
        return Ok(respond(context, "status", answer));
    }
    let nodes = Nodes::load()?;
    let chosen: Vec<(&String, &Node)> = match &args.what {
        Some(name) => {
            nodes.find(name)?;
            nodes
                .nodes
                .iter()
                .filter(|(other, _)| *other == name)
                .collect()
        }
        None => nodes.nodes.iter().collect(),
    };
    if chosen.is_empty() {
        let text = "[arc] no nodes yet; to add one: arc node add NAME USER@HOST\n";
        return Ok(context.respond("status", json!({ "nodes": [] }), text.to_owned()));
    }
    let probe = |name: &str, node: &Node| -> Result<(Duration, Answer), Error> {
        let how = How {
            limit: PROBE,
            ..How::default()
        };
        let mut connection = connect(&Peer { name, node }, how).map(|(connection, note)| {
            note.iter().for_each(|note| context.note(note));
            connection
        })?;
        let rtt = connection.ping()?;
        let request = Request::Status(request::Status {
            context: context.request(name, node)?,
            job: None,
            has_all_sessions: args.all_sessions,
        });
        match connection.ask(&request)? {
            Reply::Answer(answer) => Ok((rtt, answer)),
            _ => Err(connection.why(Lost::Broken)),
        }
    };
    let probed: Vec<_> = thread::scope(|scope| {
        let threads: Vec<_> = chosen
            .iter()
            .map(|(name, node)| scope.spawn(|| probe(name, node)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join());
        results.map(|result| result.expect("no panic")).collect()
    });
    let mut text = String::new();
    let mut data = Vec::new();
    let mut is_ok = true;
    for ((name, node), probed) in chosen.iter().zip(probed) {
        match probed {
            Ok((rtt, answer)) => {
                let rtt = rtt.as_millis();
                let tags = node.all_tags().join(",");
                text += &format!("[{name}] online ({rtt}ms) {tags}\n");
                text += &printable(&answer.text);
                let mut row = answer.data;
                row["node"] = json!(name);
                row["status"] = json!("online");
                row["rtt_ms"] = json!(rtt as u64);
                data.push(row);
            }
            Err(error) => {
                is_ok = false;
                let status = match error.code {
                    ErrorCode::Unreachable => "unreachable",
                    _ => "error",
                };
                let message = printable(&error.message);
                text += &format!("[{name}] {status}: {}\n", message.replace('\n', "\n  "));
                data.push(json!({ "node": name, "status": status, "error": error }));
            }
        }
    }
    let response = context.respond_with("status", is_ok, json!({ "nodes": data }), text);
    Ok(Response {
        exit: if is_ok { 0 } else { exit::FAILURE },
        ..response
    })
}

pub fn running(context: &Context, name: &str, node: &Node) -> Result<Vec<String>, Error> {
    let mut connection = context.connect(name, node, How::default())?;
    let request = Request::Status(request::Status {
        context: context.request(name, node)?,
        job: None,
        has_all_sessions: true,
    });
    let Reply::Answer(answer) = connection.ask(&request)? else {
        return Err(connection.why(Lost::Broken));
    };
    let jobs = answer.data["jobs"].as_array().cloned().unwrap_or_default();
    let title = |job: &Value| {
        let name = job["job"].as_str().map(|name| format!("{name} "));
        printable(&format!("{}#{}", name.unwrap_or_default(), job["run"]))
    };
    Ok(jobs.iter().map(title).collect())
}
