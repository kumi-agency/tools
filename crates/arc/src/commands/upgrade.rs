use std::time::Duration;

use arc::config::{Choice, Nodes};
use arc::deploy::runner_program;
use arc::model::{Error, ErrorCode};
use arc::request::Form;
use ash::text::command_line;

use super::jobs::{NewJob, On, There, launch};
use super::report::Report;
use super::{Context, Response};
use crate::cli::UpgradeArgs;

const PATIENCE: Duration = Duration::from_secs(300);

pub fn upgrade(context: &Context, args: UpgradeArgs) -> Result<Response, Error> {
    match args.nodes.is_empty() {
        true => here(context, &args),
        false => there(context, args),
    }
}

fn there(context: &Context, args: UpgradeArgs) -> Result<Response, Error> {
    let nodes = Nodes::load()?.choose(&Choice::Names(args.nodes))?;
    let is_windows = |node: &arc::config::Node| node.platform.is_windows();
    if let Some((name, _)) = nodes.iter().find(|(_, node)| is_windows(node)) {
        let message = format!("{name} has Windows, where arc cannot renew the tools");
        return Err(Error::new(ErrorCode::Platform, message));
    }
    let mut options = Vec::new();
    if args.back {
        options.push("--back".to_owned());
    }
    for (option, value) in [("--to", args.to), ("--from", args.from)] {
        options.extend(value.map(|value| format!("{option}={value}")));
    }
    let options: Vec<String> = ["upgrade".to_owned()].into_iter().chain(options).collect();
    let text = format!("exec {} {}", runner_program(), command_line(&options));
    let on = On {
        at_once: nodes.len(),
        nodes,
        fails_fast: false,
        wait: PATIENCE,
    };
    let job = NewJob::new(There::default(), Form::Shell(text), PATIENCE);
    let (all, unpushed) = launch(context, on, job, None)?;
    let report = Report {
        context,
        command: "upgrade",
        noun: "node",
        is_raw: false,
        max_total: usize::MAX,
        skips_offline: false,
        shows_command: false,
        needs_input: false,
        unpushed,
        again: &|nodes| {
            let words = ["arc", "upgrade"].into_iter();
            let words = words.chain(nodes.iter().map(|node| &**node));
            let words = words.map(str::to_owned);
            words.chain(options[1..].iter().cloned()).collect()
        },
    };
    report.print(all)
}

#[cfg(windows)]
fn here(_context: &Context, _args: &UpgradeArgs) -> Result<Response, Error> {
    let message = format!(
        "arc cannot renew the tools on Windows; the packages are on {}",
        arc::deploy::RELEASES
    );
    Err(Error::new(ErrorCode::Platform, message))
}

#[cfg(unix)]
fn here(context: &Context, args: &UpgradeArgs) -> Result<Response, Error> {
    use arc::upgrade::{Place, Source};

    let place = Place::of_user()?;
    let change = match args.back {
        true => place.back()?,
        false => place.install(&Source::new(args.from.as_deref(), args.to.clone())?)?,
    };
    let nodes = own::renew(&place.program("arc"))?;
    Ok(own::report(context, change, nodes))
}

#[cfg(unix)]
mod own {
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::thread;

    use arc::config::Nodes;
    use arc::model::Error;
    use arc::upgrade::Change;
    use serde::Serialize;

    use super::super::{Context, Response};

    #[derive(Serialize)]
    pub struct Renewed {
        name: String,
        ok: bool,
    }

    pub fn renew(arc: &Path) -> Result<Vec<Renewed>, Error> {
        let nodes = Nodes::load()?;
        let refresh = |name: &String| {
            let mut arc = Command::new(arc);
            arc.args(["node", "refresh", name]).stdin(Stdio::null());
            Renewed {
                name: name.clone(),
                ok: arc.output().is_ok_and(|output| output.status.success()),
            }
        };
        Ok(thread::scope(|scope| {
            let all = nodes.nodes.keys();
            let all: Vec<_> = all.map(|name| scope.spawn(|| refresh(name))).collect();
            let all = all.into_iter().map(|one| one.join().expect("no panic"));
            all.collect()
        }))
    }

    #[derive(Serialize)]
    struct Data {
        version: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        tools: Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        nodes: Vec<Renewed>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        notes: Vec<String>,
    }

    pub fn report(context: &Context, change: Change, nodes: Vec<Renewed>) -> Response {
        let Change {
            version,
            before,
            tools,
            notes,
        } = change;
        let names = tools.join(", ");
        let mut text = match &before {
            Some(before) => format!("[arc] now {version}, before {before}: {names}\n"),
            None => format!("[arc] {version} is installed: {names}\n"),
        };
        let named = |is_ok: bool| -> Vec<&str> {
            let nodes = nodes.iter().filter(|node| node.ok == is_ok);
            nodes.map(|node| &*node.name).collect()
        };
        let (ready, missing) = (named(true).join(", "), named(false).join(", "));
        if !ready.is_empty() {
            text += &format!("      ready on nodes, too: {ready}\n");
        }
        if !missing.is_empty() {
            text += &format!("      does not answer: {missing}; the next call renews it there\n");
        }
        if before.is_some() {
            text += "      new sessions of an agent read the new guide\n";
        }
        for note in &notes {
            text += &format!("      {note}\n");
        }
        let data = Data {
            version,
            before,
            tools,
            nodes,
            notes,
        };
        context.respond("upgrade", data, text)
    }
}
