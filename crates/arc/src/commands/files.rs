use std::path::{Path, PathBuf, is_separator};
use std::time::Instant;

use arc::caller::caller;
use arc::client::{Connection, How};
use arc::files;
use arc::model::{Error, ErrorCode, printable, printable_name};
use arc::proto::Lost;
use arc::pushed::{self, Push};
use arc::request::{self, Pushed, Reply, Request, batches};
use arc::sync::{self, Destination, Source, Summary};
use arc::tree::{self, Choice, Entry, What};
use ash::output::duration;
use ash::text::Text;
use serde_json::{Value, json};

use super::{Context, Response, at, find};
use crate::cli::{PullArgs, PushArgs};

const LISTED: usize = 20;

pub fn push(context: &Context, mut args: PushArgs) -> Result<Response, Error> {
    let start = Instant::now();
    let name = &args.to.node;
    let node = find(name)?;
    args.from = context.local(&args.from)?;
    let place = context.place(&args.to.path)?;
    let given = args.from.display();
    let metadata = args.from.metadata().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            Error::new(ErrorCode::NotFound, format!("there is no {given} here"))
        }
        _ => files::cannot_use(&args.from, &error),
    })?;
    let from =
        files::canonical(&args.from).map_err(|error| files::cannot_use(&args.from, &error))?;
    let is_file = !metadata.is_dir();
    if is_file && !(args.include.is_empty() && args.exclude.is_empty()) {
        let message = "--include and --exclude are for directories, and this is a file";
        return Err(Error::usage(message));
    }
    let (root, entries, notes) = match is_file {
        true => {
            let folder = from.parent().unwrap_or(&from).to_owned();
            let file = from.file_name().unwrap_or_default().into();
            let (entries, notes) = tree::scan(&folder, vec![file], None)?;
            (folder, entries, notes)
        }
        false => {
            let (entries, notes) = entries(&from, &args.include, &args.exclude)?;
            (from.clone(), entries, notes)
        }
    };
    for note in &notes {
        context.note(note);
    }
    if entries.is_empty() {
        let message = format!(
            "there is nothing to push in {given}: it has no files, or all of them are \
             ignored\nto push them all the same: --include PATTERN"
        );
        return Err(Error::usage(message));
    }

    if node.platform.is_windows() {
        let paths = entries.iter().map(|entry| entry.path.as_path());
        let odd: Vec<&Path> = paths.filter(|path| path.to_str().is_none()).collect();
        if !odd.is_empty() {
            let message = format!(
                "nothing was sent, because Windows cannot have files whose names are not valid \
                 Unicode:{}",
                tree::some(odd.into_iter())
            );
            return Err(Error::new(ErrorCode::Path, message));
        }
    }

    let caller = caller(context.session.as_deref(), &context.current)?;
    let top = tree::workspace(&root).unwrap_or(&root);
    let here = context.here().ok();
    let is_whole = here.as_ref().is_some_and(|here| here.top == from);
    let request = Request::Push(request::Push {
        context: request::Context {
            names: place.name.iter().cloned().collect(),
            ..context.request(name, &node)?
        },
        dir: place.path.clone(),
        file: is_file.then(|| match entries[0].path.as_path().file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => String::new(),
        }),
        source: Source {
            client: caller.client,
            host: caller.host,
            path: from.to_string_lossy().into_owned(),
            top: Some(top.to_string_lossy().into_owned()),
        },
        is_forced: args.force,
        is_dry_run: args.dry_run,
        own_place: (is_whole && place.name.is_none()).then(|| format!("{name}:@")),
    });
    let transfer = || -> Result<(Pushed, u64), Error> {
        let mut connection = context.connect(name, &node, How::default())?;
        connection.send(&request)?;
        for batch in batches(&entries) {
            tell(&mut connection, &batch)?;
        }
        let mut sent = 0;
        loop {
            match connection.reply(None)? {
                Reply::Others(paths) => {
                    tell(&mut connection, &tree::are_there(&root, &paths))?;
                }
                Reply::Wanted(wanted) if wanted.is_empty() => {}
                Reply::Wanted(wanted) => {
                    let wanted = wanted.iter().map(|index| entries.get(*index as usize));
                    let wanted: Option<Vec<&Entry>> = wanted.collect();
                    let wanted = wanted.ok_or_else(|| connection.why(Lost::Broken))?;
                    let result = sync::send(&root, &wanted, &connection.to);
                    sent = result.unwrap_or_default();
                }
                Reply::Pushed(pushed) => return Ok((pushed, sent)),
                _ => return Err(connection.why(Lost::Broken)),
            }
        }
    };
    let transferred = transfer().map_err(|error| match error.code {
        ErrorCode::Unreachable => {
            let message =
                format!("{error}\nno file is half written, and another push completes it");
            Error::new(error.code, message)
        }
        _ => error,
    });
    let (pushed, sent) = transferred.map_err(at(name))?;
    if let Some(here) = here.filter(|_| !args.dry_run) {
        let _ = match &pushed.file {
            Some(file) => pushed::note_file(name, &pushed.dir, file, &from, &entries[0].what),
            None => {
                let base = node.workdir();
                let (home, is_windows) = (&pushed.home, node.platform.is_windows());
                let base = pushed::whole(base, home, home, is_windows);
                let push = Push {
                    ssh: node.ssh.clone(),
                    dir: pushed.dir.clone(),
                    to: args.to.path.clone(),
                    whole: pushed::whole(&place.path, home, &base, is_windows),
                    home: home.clone(),
                    from: (&from).into(),
                    top: top.into(),
                    session: here.session,
                    called_in: here.top.into(),
                    include: args.include.clone(),
                    exclude: args.exclude.clone(),
                    state: pushed.state.clone(),
                    time_ms: pushed::now(),
                    is_compared: false,
                    restless: Vec::new(),
                };
                pushed::note(name, push, &entries)
            }
        };
    }
    let took = start.elapsed().as_millis() as u64;
    for note in &pushed.notes {
        context.note(&printable(note));
    }
    let verb = if args.dry_run { "would send" } else { "sent" };
    let dir = printable_name(&pushed.dir);
    let head = format!("[{name}] {dir}: ");
    let text = describe(&head, verb, &pushed.summary, sent, took, args.dry_run);
    let mut data = as_json(&pushed.summary, sent, took);
    data["node"] = json!(name);
    data["dir"] = json!(pushed.dir);
    data["dry_run"] = json!(args.dry_run);
    Ok(context.respond("push", data, text))
}

pub fn entries(
    from: &Path,
    include: &[String],
    exclude: &[String],
) -> Result<(Vec<Entry>, Vec<String>), Error> {
    let choice = Choice::new(from, include, exclude)?;
    let (paths, mut notes) = tree::list(from, &choice)?;
    let (entries, more) = tree::scan(from, paths, Some(&sums_of(from)?))?;
    notes.extend(more);
    tree::check_links(&entries)?;
    Ok((entries, notes))
}

pub fn sums_of(from: &Path) -> Result<PathBuf, Error> {
    let sums = files::state()?.join("sums");
    files::private_folder(&sums)?;
    let name = blake3::hash(from.as_os_str().as_encoded_bytes()).to_hex();
    Ok(sums.join(format!("{}.json", &name[..32])))
}

fn tell(connection: &mut Connection, message: &impl serde::Serialize) -> Result<(), Error> {
    if connection.to.send(message).is_ok() {
        return Ok(());
    }
    match connection.reply(None) {
        Err(error) => Err(error),
        Ok(_) => Err(connection.why(Lost::Broken)),
    }
}

fn describe(
    head: &str,
    verb: &str,
    summary: &Summary,
    sent: u64,
    took: u64,
    is_dry_run: bool,
) -> String {
    let mut parts = vec![format!(
        "{verb} {} ({})",
        plural(summary.sent.len(), "file"),
        size(summary.bytes)
    )];
    if !summary.modes.is_empty() {
        parts.push(format!("changed the mode of {}", summary.modes.len()));
    }
    if !summary.deleted.is_empty() {
        let verb = if is_dry_run {
            "would delete"
        } else {
            "deleted"
        };
        parts.push(format!("{verb} {}", summary.deleted.len()));
    }
    parts.push(format!("{} unchanged", summary.unchanged));
    let end = match is_dry_run {
        true => String::new(),
        false => format!(", {} on the way, {}", size(sent), duration(took)),
    };
    let mut text = format!("{head}{}{end}\n", parts.join(", "));
    let list = |sign: &str, paths: &[Text]| {
        let shown = paths.iter().take(LISTED);
        let shown = shown.map(|path| format!("  {sign} {}\n", tree::shown(path.as_path())));
        let mut list: String = shown.collect();
        if paths.len() > LISTED {
            list += &format!("  {sign} and {} more\n", paths.len() - LISTED);
        }
        list
    };
    if is_dry_run {
        text += &list("+", &summary.sent);
        text += &list("x", &summary.modes);
    }
    text + &list("-", &summary.deleted)
}

fn plural(count: usize, noun: &str) -> String {
    match count {
        1 => format!("1 {noun}"),
        _ => format!("{count} {noun}s"),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} B"),
        1000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

fn as_json(summary: &Summary, sent: u64, took: u64) -> Value {
    let names = |paths: &[Text]| -> Vec<String> {
        paths.iter().map(|path| path.shown().into_owned()).collect()
    };
    json!({
        "files": names(&summary.sent),
        "modes": names(&summary.modes),
        "deleted": names(&summary.deleted),
        "unchanged": summary.unchanged,
        "bytes": summary.bytes,
        "bytes_transferred": sent,
        "duration_ms": took,
    })
}

pub fn pull(context: &Context, mut args: PullArgs) -> Result<Response, Error> {
    let start = Instant::now();
    let name = &args.from.node;
    let node = find(name)?;
    args.to = context.local(&args.to)?;
    let place = context.place(&args.from.path)?;
    let request = Request::Pull(request::Pull {
        context: request::Context {
            names: place.name.into_iter().collect(),
            ..context.request(name, &node)?
        },
        path: place.path,
    });
    let mut connection = context
        .connect(name, &node, How::default())
        .map_err(at(name))?;
    let found = match connection.ask(&request).map_err(at(name))? {
        Reply::Found(found) => found,
        _ => return Err(at(name)(connection.why(Lost::Broken))),
    };
    for note in &found.notes {
        context.note(&printable(note));
    }
    let mut entries: Vec<Entry> = Vec::new();
    loop {
        match connection.from.message::<Vec<Entry>>(None) {
            Ok(batch) if batch.is_empty() => break,
            Ok(batch) => entries.extend(batch),
            Err(lost) => return Err(at(name)(connection.why(lost))),
        }
    }
    let to = context.current.join(&args.to);
    let last = args.to.as_os_str().as_encoded_bytes().last();
    let is_folder = last.is_some_and(|byte| is_separator(char::from(*byte)));
    let root = match (found.is_directory, &mut entries[..]) {
        (true, _) => sync::real_path(&to)?,
        (false, [entry]) => {
            if to.is_dir() || is_folder {
                sync::real_path(&to)?
            } else {
                let file = to
                    .file_name()
                    .ok_or_else(|| Error::usage("this is no file"))?;
                entry.path = Text(file.to_owned());
                sync::real_path(to.parent().unwrap_or(Path::new("/")))?
            }
        }
        (false, _) => return Err(at(name)(connection.why(Lost::Broken))),
    };
    if !found.is_directory && entries[0].path.as_path().components().count() != 1 {
        return Err(at(name)(connection.why(Lost::Broken)));
    }
    if !found.has_modes {
        for entry in &mut entries {
            let here = root.join(entry.path.as_path()).metadata();
            if let What::File { is_executable, .. } = &mut entry.what {
                *is_executable = here.is_ok_and(|here| tree::is_executable(&here));
            }
        }
    }
    let mut destination = Destination::open(root)?;
    let plan = destination.plan(entries, Vec::new())?;
    if let Some(conflict) = plan
        .conflict("here since the last pull")
        .filter(|_| !args.force)
    {
        return Err(conflict);
    }
    tell(&mut connection, &plan.wanted).map_err(at(name))?;
    match plan.wanted.is_empty() {
        true => destination.write(&plan, &mut std::io::empty(), None, true)?,
        false => {
            let incoming = sync::incoming(&mut connection.from);
            let mut incoming = incoming.map_err(|error| Error::io(error.to_string()))?;
            destination.write(&plan, &mut incoming, None, true)?;
        }
    }
    let summary = plan.summary();
    let took = start.elapsed().as_millis() as u64;
    let dir = destination.root.to_string_lossy().into_owned();
    let mut text = format!(
        "[{name}] pulled {} ({}) into {dir}, {} unchanged, {}\n",
        plural(summary.sent.len(), "file"),
        size(summary.bytes),
        summary.unchanged,
        duration(took)
    );
    if let ([path], false) = (&summary.sent[..], found.is_directory) {
        text = format!(
            "[{name}] pulled {} ({}), {}\n",
            printable_name(&destination.root.join(path.as_path()).to_string_lossy()),
            size(summary.bytes),
            duration(took)
        );
    }
    let mut data = as_json(&summary, 0, took);
    data.as_object_mut()
        .expect("it is an object")
        .retain(|name, _| name != "deleted" && name != "bytes_transferred");
    data["node"] = json!(name);
    data["dir"] = json!(dir);
    Ok(context.respond("pull", data, text))
}
