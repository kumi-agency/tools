use std::time::Duration;

use arc::caller::caller;
use arc::client::How;
use arc::forward::{self, Forward, Route, Wanted};
use arc::model::{Error, ErrorCode};
use arc::transport::Answers;
use serde::Serialize;

use super::{Context, Response, at, find};
use crate::cli::ForwardArgs;

const PATIENCE: Duration = Duration::from_secs(20);

pub fn forward(context: &Context, args: ForwardArgs) -> Result<Response, Error> {
    match (args.list, args.stop) {
        (true, _) => list(context),
        (_, true) => stop(context, &args),
        _ => open(context, args),
    }
}

#[derive(Serialize)]
struct Data<'a> {
    node: &'a str,
    listen: Vec<String>,
    port: u16,
    target: String,
    session: &'a str,
    problem: Option<&'a str>,
}

impl<'a> From<&'a Forward> for Data<'a> {
    fn from(forward: &'a Forward) -> Self {
        Self {
            node: &forward.node,
            listen: forward.addresses.iter().map(ToString::to_string).collect(),
            port: forward.port,
            target: forward.target.to_string(),
            session: &forward.caller.session,
            problem: forward.problem.as_deref(),
        }
    }
}

fn open(context: &Context, args: ForwardArgs) -> Result<Response, Error> {
    let Some(name) = args.node else {
        return Err(Error::usage(
            "name the node with -n, as in: arc forward -n linux 8080",
        ));
    };
    let [route] = &args.routes[..] else {
        let message = "give one port, as in: arc forward -n linux 8080";
        return Err(Error::usage(message));
    };
    let route = Route::parse(route).map_err(Error::usage)?;
    let node = find(&name)?;
    let ssh = node.ssh()?;
    let wanted = Wanted {
        node: name.clone(),
        destination: ssh.destination.clone(),
        port: route.local,
        target: route.target,
        is_windows: ssh.is_windows,
        address: args.listen,
        caller: caller(context.session.as_deref(), &context.current)?,
    };
    let is_same = |forward: &Forward| {
        let is_there = match wanted.address {
            Some(address) => forward.addresses.iter().any(|one| one.ip() == address),
            None => forward.addresses.iter().all(|one| one.ip().is_loopback()),
        };
        let other = (&forward.destination, &forward.target);
        is_there && other == (&wanted.destination, &wanted.target)
    };
    let known = forward::list()?;
    let known = known.into_iter().find(|one| one.port == wanted.port);
    if let Some(other) = known.as_ref().filter(|known| !is_same(known)) {
        return Err(Error::new(
            ErrorCode::Port,
            format!(
                "port {} of this machine is taken by another forward: {other}\n{}",
                other.port,
                instead(context, &name, &wanted)
            ),
        ));
    }
    let mut answers = ssh.probe(&wanted.target, PATIENCE).map_err(at(&name))?;
    if ssh.is_windows && answers == Answers::Yes {
        let mut runner = context.connect(&name, &node, How::default())?;
        if let Err(problem) = forward::reach(&mut runner, &wanted.target).map_err(at(&name))? {
            answers = Answers::No(problem);
        }
    }
    let forward = match known {
        Some(known) => known,
        None => forward::open(&wanted).map_err(|error| match error.code {
            ErrorCode::Port => {
                let hint = instead(context, &name, &wanted);
                Error::new(error.code, format!("{error}\n{hint}"))
            }
            _ => error,
        })?,
    };
    let target = &forward.target;
    let mut text = format!("[arc] {forward}\n");
    if let Answers::No(reason) = &answers {
        text += &format!(
            "[arc] {name} cannot connect to {target} yet: {reason}. As soon as it can, this works\n"
        );
    }
    if !forward.addresses.iter().all(|one| one.ip().is_loopback()) {
        text += "[arc] Whoever reaches this machine at that address can use it\n";
    }
    text += &format!(
        "[arc] It stays until it is stopped: `{}`\n",
        context.command(&format!("forward --stop {}", forward.port))
    );
    #[derive(Serialize)]
    struct Opened<'a> {
        #[serde(flatten)]
        forward: Data<'a>,
        answers: bool,
    }
    let data = Opened {
        forward: Data::from(&forward),
        answers: answers == Answers::Yes,
    };
    Ok(context.respond("forward", data, text))
}

fn instead(context: &Context, name: &str, wanted: &Wanted) -> String {
    let target = match &wanted.target {
        target if target.host == "localhost" => target.port.to_string(),
        target => target.to_string(),
    };
    let command = context.command(&format!("forward -n {name} 0:{target}"));
    format!("to take one that is free: {command}")
}

#[derive(Serialize)]
struct Listed<'a> {
    forwards: Vec<Data<'a>>,
}

impl<'a> Listed<'a> {
    fn new(forwards: &'a [Forward]) -> Self {
        Self {
            forwards: forwards.iter().map(Data::from).collect(),
        }
    }
}

fn list(context: &Context) -> Result<Response, Error> {
    let forwards = forward::list()?;
    let own = caller(context.session.as_deref(), &context.current)?;
    let mut text = String::new();
    for forward in &forwards {
        text += &format!("{forward}");
        if !forward.caller.is_same(&own) {
            text += &format!("  ({})", forward.caller);
        }
        text.push('\n');
        if let Some(problem) = &forward.problem {
            text += &format!("  the last connection failed: {problem}\n");
        }
    }
    if forwards.is_empty() {
        text = "[arc] no forwards; to open one: arc forward -n NODE PORT\n".to_owned();
    }
    Ok(context.respond("forward", Listed::new(&forwards), text))
}

fn stop(context: &Context, args: &ForwardArgs) -> Result<Response, Error> {
    let own = caller(context.session.as_deref(), &context.current)?;
    let known = forward::list()?;
    if args.routes.is_empty() && !args.all {
        let message = "name the port here, as in: arc forward --stop 8080, or give --all";
        return Err(Error::usage(message));
    }
    let mut wanted: Vec<Forward> = Vec::new();
    for port in &args.routes {
        let is_it = |forward: &&Forward| forward.port.to_string() == *port;
        let Some(forward) = known.iter().find(is_it) else {
            let message =
                format!("no forward has port {port} here\nto see them: arc forward --list");
            return Err(Error::new(ErrorCode::NotFound, message));
        };
        if !forward.caller.is_same(&own) && !args.force {
            let message = format!(
                "port {port} belongs to {}, so nothing was stopped\nto stop it all the same: {}",
                forward.caller,
                context.command(&format!("forward --stop {port} --force"))
            );
            return Err(Error::new(ErrorCode::Owner, message));
        }
        wanted.push(forward.clone());
    }
    if args.all {
        wanted.extend(known.into_iter().filter(|one| one.caller.is_same(&own)));
    }
    let mut text = String::new();
    for forward in &wanted {
        forward::close(forward)?;
        text += &format!("[arc] stopped {forward}\n");
    }
    if wanted.is_empty() {
        text = "[arc] no forwards of this session\n".to_owned();
    }
    Ok(context.respond("forward", Listed::new(&wanted), text))
}
