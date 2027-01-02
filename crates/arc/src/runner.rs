use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::{Component, Path};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ash::text::Text;

use crate::files;
use crate::installed;
use crate::jobs::Jobs;
use crate::model::{Error, ErrorCode};
use crate::names;
use crate::proto::{Hello, MARK, PROTOCOL, Receiver, Sender, read_message};
use crate::remote_env;
use crate::request::{
    Answer, Found, Machine, Pull, Push, Pushed, Refresh, Reply, Request, Run, batches,
};
use crate::survival;
use crate::sync::{self, Another, Destination, Pieces, Plan};
use crate::tree::{self, Entry};

pub fn main(starts_jobs: bool) -> ExitCode {
    #[cfg(windows)]
    let _ = starts_jobs;
    #[cfg(unix)]
    if starts_jobs {
        survival::enter_scope(&["runner", "--stdio", "--jobs"]);
    }
    match serve(BufReader::new(io::stdin()), io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("arc runner: {error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(mut from: impl Read + Send + 'static, to: impl Write + Send + 'static) -> io::Result<()> {
    let to = Sender::new(to);
    to.raw(MARK)?;
    to.send(&Hello::own())?;
    let Some(hello) = read_message::<Hello>(&mut from)? else {
        return Ok(());
    };
    if hello.protocol != PROTOCOL {
        return Ok(());
    }
    let request = loop {
        match read_message::<Request>(&mut from)? {
            None => return Ok(()),
            Some(Request::Ping) => to.send(&Reply::Pong)?,
            Some(request) => break request,
        }
    };
    installed::note_use();
    let reply = answer(request, &to, from).unwrap_or_else(|error| Some(Reply::Refused(error)));
    if let Some(reply) = reply {
        to.send(&reply)?;
    }
    Ok(())
}

fn answer(
    request: Request,
    to: &Sender,
    from: impl Read + Send + 'static,
) -> Result<Option<Reply>, Error> {
    let reply = match request {
        Request::Ping => Reply::Pong,
        Request::Refresh(request) => {
            to.keep_alive();
            Reply::Machine(refresh(&request)?)
        }
        Request::Leave(request) => Reply::Left {
            process: survival::leave(request.is_scoped)?,
        },
        Request::Look { process } => Reply::Looked(survival::look(&process)?),
        Request::UseScope { on } => {
            #[cfg(unix)]
            survival::use_scope(on)?;
            let _ = on;
            Reply::Done
        }
        Request::Run(request) => Reply::Answer(run(request, to, from)?),
        Request::Wait(request) => {
            end_with(to, from);
            let jobs = Jobs::open(request.context)?;
            let number = jobs.number(&request.job)?;
            let limit = request.limit_ms.map(Duration::from_millis);
            Reply::Answer(jobs.wait(number, limit, request.shows_command)?)
        }
        Request::Log(request) => {
            end_with(to, from);
            let jobs = Jobs::open(request.context.clone())?;
            Reply::Answer(match request.is_raw {
                true => jobs.raw(&request, &mut Pieces::new(to))?,
                false => jobs.log(&request)?,
            })
        }
        Request::Stop(request) => {
            to.keep_alive();
            let jobs = Jobs::open(request.context.clone())?;
            Reply::Answer(jobs.stop(&request)?)
        }
        Request::Reach { host, port } => {
            to.keep_alive();
            Reply::Reached(reach(&host, port))
        }
        Request::Push(request) => {
            to.keep_alive();
            let mut from = Receiver::new(from);
            Reply::Pushed(push(&request, to, &mut from)?)
        }
        Request::Pull(request) => {
            to.keep_alive();
            let mut from = Receiver::new(from);
            pull(&request, to, &mut from)?;
            return Ok(None);
        }
        Request::Status(request) => {
            end_with(to, from);
            let jobs = Jobs::open(request.context.clone())?;
            Reply::Answer(jobs.status(&request)?)
        }
    };
    Ok(Some(reply))
}

fn refresh(request: &Refresh) -> Result<Machine, Error> {
    let environment = remote_env::refresh()?;
    let home = files::home()?;
    let workdir = files::expand(request.workdir.as_ref(), &home, &home);
    let names = environment.variables.iter();
    Ok(Machine {
        has_workdir: workdir.is_dir(),
        workdir: workdir.to_string_lossy().into_owned(),
        variables: names.map(|(name, _)| name.shown().into_owned()).collect(),
        problem: environment.problem,
    })
}

fn end_with(to: &Sender, from: impl Read + Send + 'static) {
    to.keep_alive();
    let mut from = Receiver::new(from);
    thread::spawn(move || {
        while from.next(None).is_ok() {}
        std::process::exit(0);
    });
}

fn run(request: Run, to: &Sender, from: impl Read + Send + 'static) -> Result<Answer, Error> {
    let environment = remote_env::known()?;
    unsafe { environment.apply() };
    for (name, value) in request.env.iter().filter(|(name, _)| *name != "HOME") {
        unsafe { std::env::set_var(name, value) };
    }
    let jobs = Jobs::open(request.context.clone())?;
    let number = jobs.start(&request)?;
    let _ = to.send(&Reply::Started { run: number });
    crate::jobs::checkpoint("told");
    end_with(to, from);
    let wait = Duration::from_millis(request.wait_ms);
    let mut answer = match request.ready {
        Some(_) => jobs.wait_until_ready(number, wait)?,
        None => jobs.wait(number, Some(wait), false)?,
    };
    if request.name.is_some() && request.ready.is_none() && answer.is_open() {
        answer.exit = 0;
    }
    answer.notes.extend(environment.problem);
    Ok(answer)
}

fn reach(host: &str, port: u16) -> Result<IpAddr, String> {
    const LIMIT: Duration = Duration::from_secs(5);
    let addresses = (host, port).to_socket_addrs();
    let addresses = addresses.map_err(|error| format!("there is no host '{host}': {error}"))?;
    let mut problem = format!("the host '{host}' has no address");
    let (sender, answers) = mpsc::channel();
    for address in addresses {
        let sender = sender.clone();
        thread::spawn(move || {
            let answer = TcpStream::connect_timeout(&address, LIMIT);
            let _ = sender.send(answer.map(|_| address.ip()));
        });
    }
    drop(sender);
    for answer in answers {
        match answer {
            Ok(address) => return Ok(address),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                problem = "Connection refused".to_owned();
            }
            Err(error) => problem = error.to_string(),
        }
    }
    Err(problem)
}

fn receive_entries(from: &mut Receiver) -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    loop {
        let batch: Vec<Entry> = from.message(None).map_err(|_| broken_off())?;
        if batch.is_empty() {
            return Ok(entries);
        }
        entries.extend(batch);
    }
}

fn broken_off() -> Error {
    Error::new(ErrorCode::Unreachable, "the connection was lost")
}

fn sending(result: io::Result<()>) -> Result<(), Error> {
    result.map_err(|_| broken_off())
}

fn push(request: &Push, to: &Sender, from: &mut Receiver) -> Result<Pushed, Error> {
    let mut entries = receive_entries(from)?;
    names::check_are_free(&request.context)?;
    let home = files::home()?;
    let workdir = files::expand(request.context.workdir.as_ref(), &home, &home);
    let given = files::expand(request.dir.as_ref(), &home, &workdir);
    let mut given = sync::real_path(&given)?;
    if let Some(name) = &request.file {
        #[cfg(windows)]
        crate::windows::check_name(name.as_ref())?;
        if given.is_dir() || request.dir.ends_with(std::path::is_separator) {
            given.push(name);
        }
        let root = sync::root_of(&given)?;
        let path = given.strip_prefix(&root).unwrap_or(&given).to_owned();
        for entry in &mut entries {
            entry.path = tree::portable(&path);
        }
        given = root;
    }
    let mut destination = Destination::open(given)?;
    let file = request.file.as_ref().map(|_| entries[0].path.clone());
    let gone = match request.file {
        Some(_) => Vec::new(),
        None => {
            let others = destination.others(&entries, &request.source, request.is_forced);
            sending(to.send(&Reply::Others(others.clone())))?;
            let are_there: Vec<bool> = from.message(None).map_err(|_| broken_off())?;
            let others = others.into_iter().zip(are_there);
            let gone = others.filter(|(_, is_there)| !is_there);
            gone.map(|(path, _)| path).collect()
        }
    };
    let plan = destination.plan(entries, gone)?;
    let is_file = request.file.is_some();
    let another = destination.of_another(&plan, &request.source, is_file);
    let mut notes = Vec::new();
    let mut is_theirs = false;
    if !request.is_forced {
        if let Some(another) = another {
            let before = format!("{} on {}", another.before.path, another.before.host);
            if !another.changes.is_empty() {
                return Err(taken(request, &destination, &plan, &another, &before));
            }
            is_theirs = true;
            notes.push(format!(
                "the files there are the same, but came from {before}: a push from here that \
                 changes something will stop"
            ));
        }
        if let Some(conflict) = plan.conflict("on the node since the last push") {
            return Err(conflict);
        }
    }
    let jobs = Jobs::open(request.context.clone())?;
    let running = jobs.running_in(&destination.root);
    if !running.is_empty() && !plan.is_nothing() {
        let running = running.join(", ");
        notes.push(format!("a job runs in this directory: {running}"));
    }
    if !request.is_dry_run {
        sending(to.send(&Reply::Wanted(plan.wanted.clone())))?;
        let source = Some(request.source.clone());
        match plan.wanted.is_empty() {
            true if is_theirs => {}
            true => destination.write(&plan, &mut io::empty(), source, is_file)?,
            false => {
                let mut incoming = sync::incoming(from).map_err(|_| broken_off())?;
                destination.write(&plan, &mut incoming, source, is_file)?;
            }
        }
    }
    Ok(Pushed {
        dir: destination.root.to_string_lossy().into_owned(),
        summary: plan.summary(),
        notes,
        home: home.to_string_lossy().into_owned(),
        state: destination.state(),
        file,
    })
}

fn taken(
    request: &Push,
    destination: &Destination,
    plan: &Plan,
    another: &Another,
    before: &str,
) -> Error {
    let dir = request.dir.trim_end_matches('/');
    let has_name = matches!(
        Path::new(dir).components().next_back(),
        Some(Component::Normal(_))
    );
    let other = match &request.own_place {
        Some(own) => format!(", such as {own}, and run there"),
        None if has_name && dir != "~" && request.file.is_none() => {
            format!(", such as {}:{dir}-2, and run there", request.context.node)
        }
        None => String::new(),
    };
    let changed = match plan.conflict("on the node as well") {
        Some(_) => "\nsome of them were changed on the node as well, which --force does not keep",
        None => "",
    };
    let message = format!(
        "nothing was written: the last push into {} came from {before}, and this one would change \
         its files:{}{changed}\nto keep both: push into another place{other}\nto replace the files \
         of that push, if nobody needs them any more: --force",
        tree::shown(&destination.root),
        tree::some(another.changes.iter().map(Text::as_path)),
    );
    Error::new(ErrorCode::Conflict, message)
}

fn pull(request: &Pull, to: &Sender, from: &mut Receiver) -> Result<(), Error> {
    names::check_are_free(&request.context)?;
    let home = files::home()?;
    let workdir = files::expand(request.context.workdir.as_ref(), &home, &home);
    let path = files::expand(request.path.as_ref(), &home, &workdir);
    let metadata = path.metadata().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            let message = format!("there is no {}", tree::shown(&path));
            Error::new(ErrorCode::NotFound, message)
        }
        _ => files::cannot_use(&path, &error),
    })?;
    let is_directory = metadata.is_dir();
    let path = files::canonical(&path).map_err(|error| files::cannot_use(&path, &error))?;
    let (root, paths) = match is_directory {
        true => (path.clone(), tree::list_all(&path)?),
        false => {
            let name = path.file_name().unwrap_or_default();
            let folder = path.parent().unwrap_or(&path).to_owned();
            (folder, vec![name.into()])
        }
    };
    let (entries, notes) = tree::scan(&root, paths, None)?;
    #[cfg(windows)]
    tree::check_links(&entries)?;
    if !is_directory && entries.is_empty() {
        let message = format!("{} is neither a file nor a directory", tree::shown(&path));
        return Err(Error::new(ErrorCode::Path, message));
    }
    sending(to.send(&Reply::Found(Found {
        is_directory,
        has_modes: cfg!(unix),
        notes,
    })))?;
    for batch in batches(&entries) {
        sending(to.send(&batch))?;
    }
    let wanted: Vec<u32> = from.message(None).map_err(|_| broken_off())?;
    let wanted: Vec<&Entry> = wanted
        .iter()
        .filter_map(|index| entries.get(*index as usize))
        .collect();
    if !wanted.is_empty() {
        sending(sync::send(&root, &wanted, to).map(drop))?;
    }
    Ok(())
}
