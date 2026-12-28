use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::host::Failure;
use super::tools::Answer;
use crate::model::{Error, ErrorCode};
use crate::process;
use crate::program;
use crate::session::Session;
use crate::targets::{Place, split_name};

const NEEDS: &str = "names such as @lib need aed 0.1.0 or newer";
const LIMIT: Duration = Duration::from_secs(10);

pub fn split(path: &Path) -> Option<(&str, &Path)> {
    let (_, rest) = split_name(path)?;
    let first = path.components().next()?;
    Some((first.as_os_str().to_str()?, rest))
}

pub fn in_session(mut place: Place, session: &Session) -> Place {
    let id = session.id.as_str().into();
    place.own_env.vars.insert("ASH_SESSION".to_owned(), id);
    place
}

pub struct Names<'a> {
    place: &'a Place,
    known: Known,
}

pub type Known = BTreeMap<String, PathBuf>;

impl<'a> Names<'a> {
    pub fn new(place: &'a Place) -> Self {
        Self {
            place,
            known: Known::new(),
        }
    }

    pub fn into_known(self) -> Known {
        self.known
    }

    pub fn whole(&mut self, path: &Path) -> Result<PathBuf, Failure> {
        let usual = self.place.dir.as_path().join(path);
        let Some((first, rest)) = split(path) else {
            return Ok(usual);
        };
        let beside = self.place.dir.as_path().join(first);
        let is_beside = beside.symlink_metadata().is_ok();
        if is_beside && !beside.is_dir() {
            return Ok(usual);
        }
        if !is_beside && rest.components().any(|part| part == Component::ParentDir) {
            let message = format!("{}: '..' cannot follow a name", path.display());
            return Err(Error::usage(message).into());
        }
        if !self.known.contains_key(first) {
            let found = ask(first, path, self.place)?;
            if found.is_none() && !is_beside {
                let message = format!("{NEEDS}; for a directory {first} here, write ./{first}");
                return Err(Error::new(ErrorCode::Tool, message).into());
            }
            self.known.insert(first.to_owned(), found.unwrap_or(beside));
        }
        Ok(self.known[first].join(rest))
    }
}

fn ask(name: &str, path: &Path, place: &Place) -> Result<Option<PathBuf>, Failure> {
    let tool = |problem: &str| Failure::from(Error::new(ErrorCode::Tool, problem));
    let file = format!("{name}/.ash-{}", std::process::id());
    let args = ["--json", "diff", "--allow-generated", "--root", "/", &file];
    let text = output(&args, "@@ create\nx\n", place)
        .map_err(|problem| tool(&format!("{NEEDS}: {problem}")))?;
    let Ok(answer) = serde_json::from_slice::<Answer>(&text) else {
        return Err(tool(&format!("{NEEDS}, and the one on PATH is another")));
    };
    if let Some(error) = answer.error {
        let shown = path.to_string_lossy();
        let quoted = serde_json::to_string(&shown).expect("text serializes");
        let inner = &quoted[1..quoted.len() - 1];
        return Err(Failure {
            code: error.code,
            message: format!("aed: {}", error.message.replace(&file, &shown)),
            log: None,
            data: answer.data.map(|data| data.get().replace(&file, inner)),
        });
    }
    let found = answer.changed().into_iter().next();
    let found = found.ok_or_else(|| tool("aed does not say where a file would be"))?;
    let directory = found.resolved_path.as_deref().and_then(Path::parent);
    Ok(directory.map(Path::to_owned))
}

fn output(args: &[&str], input: &str, place: &Place) -> Result<Vec<u8>, String> {
    let variables = place.variables().map_err(|error| error.message)?;
    let path = variables
        .get("PATH")
        .map(|path| path.as_os_str().to_owned());
    let path = path.or_else(|| std::env::var_os("PATH"));
    let dir = place.dir.as_path();
    let program = program::find("aed".as_ref(), path.as_deref(), None, dir);
    let program = program.map_err(|_| {
        "command not found: aed\nto install it: https://github.com/kumi-agency/tools/tree/main/crates/aed".to_owned()
    })?;
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(
            variables
                .iter()
                .map(|(name, value)| (name, value.as_os_str())),
        )
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = process::spawn(&mut command).map_err(|error| error.to_string())?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let _ = stdin.map(|mut stdin| stdin.write_all(input.as_bytes()));
    let (sender, text) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        let read = stdout.map(|mut stdout| stdout.read_to_end(&mut text));
        let _ = sender.send(read.map(|_| text));
    });
    let text = text.recv_timeout(LIMIT);
    if text.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    let text = text.map_err(|_| format!("aed did not answer within {} s", LIMIT.as_secs()))?;
    Ok(text.unwrap_or_default())
}
