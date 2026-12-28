use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::thread;
use std::time::Duration;

use arc::client::{Connection, Failure, How, open_installed};
use arc::config::{Node, Nodes};
use arc::deploy;
use arc::files;
use arc::forward;
use arc::model::{Error, ErrorCode, VERSION, exit, printable, printable_name};
use arc::request::{Leave, Looked, Machine, Refresh, Reply, Request};
use arc::transport::{Reuse, Ssh};
use ash::text::command_line;
use serde::Serialize;

use super::{Context, Response, at, find, jobs};
use crate::cli::{NodeAddArgs, NodeCommand, NodeRefreshArgs, NodeRmArgs};

const AFTERMATH: Duration = Duration::from_millis(1500);
const MAX_NAMED: usize = 10;

pub fn node(context: &Context, command: NodeCommand) -> Result<Response, Error> {
    match command {
        NodeCommand::Add(args) => add(context, args),
        NodeCommand::Rm(args) => rm(context, args),
        NodeCommand::Ls => ls(context),
        NodeCommand::Refresh(args) => refresh(context, args),
        NodeCommand::Doctor { name } => doctor(context, &name),
    }
}

#[derive(Serialize)]
struct NodeData {
    name: String,
    ssh: String,
    platform: &'static str,
    tags: Vec<String>,
    workdir: String,
    env: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rtt_ms: Option<u64>,
}

impl NodeData {
    fn new(name: &str, node: &Node) -> Self {
        Self {
            name: name.to_owned(),
            ssh: node.ssh.clone(),
            platform: node.platform.target(),
            tags: node.all_tags(),
            workdir: node.workdir().to_owned(),
            env: node.env.keys().cloned().collect(),
            rtt_ms: None,
        }
    }
}

fn runner_binary(context: &Context, given: Option<PathBuf>) -> Result<Option<PathBuf>, Error> {
    given.map(|path| context.local(&path)).transpose()
}

fn add(context: &Context, args: NodeAddArgs) -> Result<Response, Error> {
    let name = args.name;
    let known = Nodes::load()?;
    let is_taken = |nodes: &Nodes| nodes.nodes.contains_key(&name) && !args.force;
    let taken = || {
        let message = format!("there is a node '{name}' already; to replace it, add --force");
        Error::new(ErrorCode::Node, message)
    };
    if is_taken(&known) {
        return Err(taken());
    }
    let mut ssh = Ssh::new(&args.ssh)?;
    let runner = runner_binary(context, args.runner_binary)?;
    let platform = deploy::detect(&ssh)?;
    ssh.is_windows = platform.is_windows();
    let mut connection = install_if_missing(context, &name, &ssh, runner.as_deref())?;
    let rtt = connection.ping()?;
    let mut machine = ask_machine(&mut connection, args.workdir.as_deref())?;
    drop(connection);
    if let Some(workdir) = &args.workdir
        && !machine.has_workdir
    {
        if let Some(local) = local_home(workdir) {
            let message = format!(
                "no such directory on {name}: {workdir}\nyour shell has put the home directory of \
                 this machine there; to use that of {name}: --workdir {}",
                command_line(&[format!("~/{local}")]),
            );
            return Err(Error::new(ErrorCode::Directory, message));
        }
        context.note(&format!(
            "{} does not exist on {name} yet",
            printable_name(&machine.workdir)
        ));
    }
    if let Some(problem) = machine.problem.take() {
        context.note(&printable(&problem));
    }
    check_survival(&ssh)?;
    let node = Node {
        ssh: args.ssh,
        workdir: args.workdir,
        platform,
        tags: args.tags,
        env: args.env.into_iter().collect(),
    };
    Nodes::update(|nodes| match is_taken(nodes) {
        true => Err(taken()),
        false => Ok(nodes.nodes.insert(name.clone(), node.clone())),
    })?;
    let mut data = NodeData::new(&name, &node);
    data.workdir = printable_name(&machine.workdir);
    data.rtt_ms = Some(rtt.as_millis() as u64);
    let text = format!(
        "[arc] added {name}: {}, {}ms, workdir {}, tags {}\n",
        data.platform,
        rtt.as_millis(),
        data.workdir,
        data.tags.join(",")
    );
    Ok(context.respond("node", data, text))
}

fn install_if_missing(
    context: &Context,
    name: &str,
    ssh: &Ssh,
    given: Option<&Path>,
) -> Result<Connection, Error> {
    let how = How::default();
    if given.is_none() {
        match Connection::open(ssh, how) {
            Ok(connection) => return Ok(connection),
            Err(Failure::Error(error)) => return Err(error),
            Err(Failure::NotInstalled { .. }) => {}
        }
    }
    deploy::install(ssh, deploy::detect(ssh)?, given)?;
    context.note(&format!("installed runner {VERSION} on {name}"));
    open_installed(ssh, how)
}

fn ask_machine(connection: &mut Connection, workdir: Option<&str>) -> Result<Machine, Error> {
    let workdir = workdir.unwrap_or("~").to_owned();
    match connection.ask(&Request::Refresh(Refresh { workdir }))? {
        Reply::Machine(machine) => Ok(machine),
        _ => Err(unexpected()),
    }
}

fn unexpected() -> Error {
    Error::new(ErrorCode::Protocol, "the runner has given another answer")
}

pub fn local_home(path: &str) -> Option<String> {
    let home = files::home().ok()?;
    let rest = Path::new(path).strip_prefix(&home).ok()?;
    (home != Path::new("/")).then(|| rest.to_string_lossy().replace(MAIN_SEPARATOR, "/"))
}

fn check_survival(ssh: &Ssh) -> Result<(), Error> {
    let how = How {
        reuse: Reuse::Fresh,
        ..How::default()
    };
    let ask = |request: &Request| open_installed(ssh, how)?.ask(request);
    let survives = |is_scoped: bool| -> Result<Looked, Error> {
        let Reply::Left { process } = ask(&Request::Leave(Leave { is_scoped }))? else {
            return Err(unexpected());
        };
        thread::sleep(AFTERMATH);
        match ask(&Request::Look { process })? {
            Reply::Looked(looked) => Ok(looked),
            _ => Err(unexpected()),
        }
    };
    let plain = survives(false)?;
    if plain.is_alive {
        ask(&Request::UseScope { on: false })?;
        return Ok(());
    }
    if ssh.is_windows {
        let message = "the ssh server of this machine ends every process of a connection with it, \
                       and lets none of them leave, so no job would outlive its connection\nthe \
                       server that comes with Windows allows that, from version 8.1 on";
        return Err(Error::new(ErrorCode::Survival, message));
    }
    let user = printable_name(&plain.user);
    let refused = |problem: &str, remedy: &str| {
        let message = format!(
            "this machine ends every process of a user who logs out, so no job would outlive its \
             connection\n{problem}\n{remedy}"
        );
        Err(Error::new(ErrorCode::Survival, message))
    };
    let by_admin = "an administrator can change that with KillUserProcesses=no in \
                    /etc/systemd/logind.conf";
    let linger =
        format!("run this there, and then add the node again: loginctl enable-linger {user}");
    match survives(true) {
        Ok(looked) if looked.is_alive && looked.lingers != Some(true) => refused(
            "a scope of the user manager of systemd would do, but that ends with the last login",
            &linger,
        ),
        Ok(looked) if looked.is_alive => {
            ask(&Request::UseScope { on: true })?;
            Ok(())
        }
        Ok(looked) if looked.lingers == Some(false) => {
            refused("a scope of systemd does not change that", &linger)
        }
        Ok(_) => refused("a scope of systemd does not change that", by_admin),
        Err(error) if error.code == ErrorCode::Survival => refused(
            &printable(&error.message),
            &format!("{linger}\nor {by_admin}"),
        ),
        Err(error) => Err(error),
    }
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    ok: Option<bool>,
    detail: String,
}

struct Doctor {
    checks: Vec<Check>,
}

impl Doctor {
    fn note<T>(
        &mut self,
        name: &'static str,
        result: Result<T, Error>,
        detail: impl FnOnce(&T) -> String,
    ) -> Option<T> {
        let (value, ok, detail) = match result {
            Ok(value) => {
                let detail = detail(&value);
                (Some(value), true, detail)
            }
            Err(error) => (None, false, error.message),
        };
        self.checks.push(Check {
            name,
            ok: Some(ok),
            detail: printable(&detail),
        });
        value
    }

    fn examine(&mut self, context: &Context, name: &str, node: &Node) -> Option<()> {
        let ssh = self.note(
            "ssh",
            node.ssh().and_then(|ssh| {
                let platform = deploy::detect(&ssh)?;
                let is_windows = platform.is_windows();
                Ok((Ssh { is_windows, ..ssh }, platform))
            }),
            |_| format!("logs in as {} without a question", node.ssh),
        );
        let (ssh, platform) = ssh?;
        let is_known = match platform == node.platform {
            true => Ok(platform),
            false => Err(Error::new(
                ErrorCode::Platform,
                format!(
                    "{}, but it was {} when the node was added; to add it again: {}",
                    platform.target(),
                    node.platform.target(),
                    command_line(&["arc", "node", "add", "--force", name, &node.ssh]),
                ),
            )),
        };
        self.note("system", is_known, |platform| platform.target().to_owned());
        let connection = install_if_missing(context, name, &ssh, None).and_then(|mut open| {
            let rtt = open.ping()?;
            Ok((open, rtt))
        });
        let connection = self.note("runner", connection, |(_, rtt)| {
            format!("{VERSION}, answers in {}ms", rtt.as_millis())
        });
        let (mut connection, _) = connection?;
        let machine = ask_machine(&mut connection, node.workdir.as_deref());
        drop(connection);
        let variables = machine.and_then(|machine| match &machine.problem {
            Some(problem) => Err(Error::io(problem.clone())),
            None => Ok(machine),
        });
        let machine = self.note("environment", variables, |machine| {
            let count = machine.variables.len();
            format!("{count} variables of the login shell, read again")
        });
        if let Some(machine) = machine {
            let workdir = match machine.has_workdir {
                true => Ok(()),
                false => Err(Error::new(
                    ErrorCode::Directory,
                    format!("no such directory: {}", machine.workdir),
                )),
            };
            self.note("workdir", workdir, |()| machine.workdir.clone());
        }
        self.note("survival", check_survival(&ssh), |()| {
            "jobs go on when the connection ends".to_owned()
        });
        Some(())
    }
}

fn doctor(context: &Context, name: &str) -> Result<Response, Error> {
    const ALL: [&str; 6] = [
        "ssh",
        "system",
        "runner",
        "environment",
        "workdir",
        "survival",
    ];

    let node = find(name)?;
    let mut doctor = Doctor { checks: Vec::new() };
    doctor.examine(context, name, &node);
    let mut checks = doctor.checks;
    for missing in ALL {
        if checks.iter().all(|check| check.name != missing) {
            checks.push(Check {
                name: missing,
                ok: None,
                detail: "not checked, because of what failed before".to_owned(),
            });
        }
    }
    let is_ok = checks.iter().all(|check| check.ok == Some(true));
    let line = |check: &Check| {
        let sign = match check.ok {
            Some(true) => "ok  ",
            Some(false) => "FAIL",
            None => "-   ",
        };
        let detail = check.detail.replace('\n', "\n                   ");
        format!("  {sign} {:<12} {detail}\n", check.name)
    };
    let text = format!(
        "[{name}] {}\n",
        if is_ok {
            "all is well"
        } else {
            "needs a repair"
        }
    );
    let text = text + &checks.iter().map(line).collect::<String>();
    #[derive(Serialize)]
    struct Data {
        name: String,
        checks: Vec<Check>,
    }
    let data = Data {
        name: name.to_owned(),
        checks,
    };
    let response = context.respond_with("node", is_ok, data, text);
    Ok(Response {
        exit: if is_ok { 0 } else { exit::FAILURE },
        ..response
    })
}

#[derive(Serialize)]
struct RefreshData {
    name: String,
    variables: Vec<String>,
    problem: Option<String>,
}

fn refresh(context: &Context, args: NodeRefreshArgs) -> Result<Response, Error> {
    let name = &args.name;
    let node = find(name)?;
    let runner = runner_binary(context, args.runner_binary)?;
    let ssh = node.ssh()?;
    let connection = install_if_missing(context, name, &ssh, runner.as_deref());
    let mut connection = connection.map_err(at(name))?;
    let machine = ask_machine(&mut connection, node.workdir.as_deref()).map_err(at(name))?;
    let problem = machine.problem.map(|problem| printable(&problem));
    let text = match &problem {
        None => format!(
            "[arc] {name}: read {} variables of the login shell\n",
            machine.variables.len()
        ),
        Some(problem) => format!("[arc] {name}: {problem}\n"),
    };
    let is_ok = problem.is_none();
    let data = RefreshData {
        name: name.clone(),
        variables: machine
            .variables
            .iter()
            .map(|name| printable_name(name))
            .collect(),
        problem,
    };
    let response = context.respond_with("node", is_ok, data, text);
    Ok(Response {
        exit: if is_ok { 0 } else { exit::FAILURE },
        ..response
    })
}

fn ls(context: &Context) -> Result<Response, Error> {
    let nodes = Nodes::load()?;
    let data: Vec<NodeData> = nodes
        .nodes
        .iter()
        .map(|(name, node)| NodeData::new(name, node))
        .collect();
    let line = |node: &NodeData| {
        let env = match node.env.len() {
            0 => String::new(),
            count => {
                let names = node.env[..count.min(MAX_NAMED)].join(",");
                let more = if count > MAX_NAMED { ",..." } else { "" };
                format!(" env {names}{more}")
            }
        };
        format!(
            "[{}] {} {} workdir {}{env}\n",
            node.name,
            node.ssh,
            node.tags.join(","),
            node.workdir
        )
    };
    let text = match data.is_empty() {
        true => "[arc] no nodes yet; to add one: arc node add NAME USER@HOST\n".to_owned(),
        false => data.iter().map(line).collect(),
    };
    #[derive(Serialize)]
    struct Data {
        nodes: Vec<NodeData>,
    }
    Ok(context.respond("node", Data { nodes: data }, text))
}

fn rm(context: &Context, args: NodeRmArgs) -> Result<Response, Error> {
    let name = &args.name;
    let node = find(name)?;
    let mut forwards = forward::list()?;
    forwards.retain(|forward| forward.node == *name);
    if !args.force {
        if let [first, ..] = &forwards[..] {
            let message = format!(
                "a port still leads there: {first}\nto close it: {}",
                context.command(&format!("forward --stop {}", first.port))
            );
            return Err(Error::new(ErrorCode::Running, message));
        }
        let anyway = format!("to forget it all the same: arc node rm {name} --force");
        let running = jobs::running(context, name, &node).map_err(|error| {
            let message = format!("cannot tell whether jobs run on {name}: {error}\n{anyway}");
            Error::new(error.code, message)
        })?;
        if !running.is_empty() {
            let message = format!("jobs still run on {name}: {}\n{anyway}", running.join(", "));
            return Err(Error::new(ErrorCode::Running, message));
        }
    }
    for forward in &forwards {
        forward::close(forward)?;
    }
    Nodes::update(|nodes| Ok(nodes.nodes.remove(name)))?;
    #[derive(Serialize)]
    struct Data<'a> {
        name: &'a str,
    }
    let text = format!("[arc] forgot {name}; what is installed there stays\n");
    Ok(context.respond("node", Data { name }, text))
}
