use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Error, ErrorCode};
use crate::process;
use crate::program;
use crate::session::{Session, workspace};
use crate::targets::Place;
use crate::text::Text;

const MAX_KEPT: usize = 50;
const PREFIX: &str = "script-";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct How {
    pub file: Option<Text>,
    pub current: Text,
    pub place: Place,
    pub edits: Vec<Text>,
    pub timeout_ms: Option<u64>,
    pub concurrency: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Kept {
    pub number: u64,
    pub how: How,
    pub code: String,
    folder: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub key: u64,
    pub run: u64,
}

fn path(folder: &Path, number: u64, kind: &str) -> PathBuf {
    folder.join(format!("{PREFIX}{number}.{kind}"))
}

fn numbers(folder: &Path) -> Vec<u64> {
    let number = |entry: fs::DirEntry| -> Option<u64> {
        let name = entry.file_name();
        let number = name.to_str()?.strip_prefix(PREFIX)?.strip_suffix(".js")?;
        number.parse().ok()
    };
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut numbers: Vec<u64> = entries.filter_map(number).collect();
    numbers.sort_unstable_by(|a, b| b.cmp(a));
    numbers
}

impl Kept {
    pub fn new(session: &Session, how: How, code: &str) -> Result<Self, Error> {
        let _lock = session.lock()?;
        let folder = session.logs();
        let known = numbers(&folder);
        let number = known.first().map_or(1, |last| last + 1);
        let write = || -> io::Result<()> {
            let json = serde_json::to_vec(&how)?;
            process::private_file(&path(&folder, number, "json"))?.write_all(&json)?;
            process::private_file(&path(&folder, number, "calls"))?;
            process::private_file(&path(&folder, number, "js"))?.write_all(code.as_bytes())
        };
        write().map_err(|error| Error::io(format!("the script could not be kept: {error}")))?;
        for old in known.iter().skip(MAX_KEPT - 1) {
            for kind in ["js", "json", "calls"] {
                let _ = fs::remove_file(path(&folder, *old, kind));
            }
        }
        Ok(Self {
            number,
            how,
            code: code.to_owned(),
            folder,
        })
    }

    pub fn load(session: &Session, number: u64) -> Result<Self, Error> {
        let folder = session.logs();
        let read = || -> io::Result<(How, String)> {
            let how = fs::read(path(&folder, number, "json"))?;
            let code = fs::read_to_string(path(&folder, number, "js"))?;
            Ok((serde_json::from_slice(&how)?, code))
        };
        let (how, code) = read().map_err(|_| {
            let known = numbers(&folder);
            let others = match &known[..] {
                [] => "no script has run in it yet".to_owned(),
                [last, ..] => format!("the latest is {last}"),
            };
            let message = format!("session {} has no script {number}; {others}", session.id);
            Error::new(ErrorCode::NotFound, message)
        })?;
        Ok(Self {
            number,
            how,
            code,
            folder,
        })
    }

    pub fn latest(session: &Session, current: &Path, file: Option<&Path>) -> Result<Self, Error> {
        let area = |dir: &Path| workspace(dir).unwrap_or(dir).to_owned();
        let here = area(current);
        let is_it = |kept: &Self| {
            let other = kept.how.file.as_ref().map(Text::as_path);
            let is_here = area(kept.how.current.as_path()) == here;
            if file.is_some() {
                other == file
            } else {
                is_here
            }
        };
        let mut all = numbers(&session.logs()).into_iter();
        let found = all.find_map(|number| Self::load(session, number).ok().filter(is_it));
        found.ok_or_else(|| {
            let what = match file {
                Some(file) => format!("{} has not run", file.display()),
                None => "no script has run here".to_owned(),
            };
            let message = format!(
                "{what} in session {}, so there is none to go on with",
                session.id
            );
            Error::new(ErrorCode::NotFound, message)
        })
    }

    pub fn path(&self) -> PathBuf {
        path(&self.folder, self.number, "js")
    }

    pub fn calls(&self) -> Vec<Call> {
        let text = fs::read_to_string(path(&self.folder, self.number, "calls")).unwrap_or_default();
        let call = |line: &str| -> Option<Call> {
            let (key, run) = line.split_once(' ')?;
            Some(Call {
                key: key.parse().ok()?,
                run: run.parse().ok()?,
            })
        };
        text.lines().filter_map(call).collect()
    }

    pub fn journal(&self, before: Vec<Call>) -> Journal {
        let calls = path(&self.folder, self.number, "calls");
        Journal {
            before,
            file: OpenOptions::new().append(true).open(calls).ok(),
            reused: Vec::new(),
        }
    }
}

pub fn fixed(kept: &Kept, pairs: &[String]) -> Result<String, Error> {
    let mut code = kept.code.clone();
    for [old, new] in pairs.as_chunks::<2>().0 {
        let count = match old.is_empty() {
            true => 0,
            false => code.matches(old.as_str()).count(),
        };
        if count != 1 {
            let found = match count {
                0 => "is not in".to_owned(),
                count => format!("is {count} times in"),
            };
            let message = format!(
                "'{old}' {found} script {}, so nothing has run; the script: {}",
                kept.number,
                kept.path().display()
            );
            return Err(Error::usage(message));
        }
        code = code.replacen(old.as_str(), new, 1);
    }
    Ok(code)
}

pub fn patched(kept: &Kept) -> Result<String, Error> {
    let folder = kept.folder.join(format!("patch-{}", std::process::id()));
    let failed = |error: io::Error| Error::io(format!("the script could not be changed: {error}"));
    let file = Path::new("script.js");
    let change = || -> io::Result<(std::process::Output, String)> {
        fs::create_dir_all(&folder)?;
        process::private_file(&folder.join(file))?.write_all(kept.code.as_bytes())?;
        let env = std::env::var_os;
        let (path, extensions) = (env("PATH"), env("PATHEXT"));
        let aed = program::find(
            "aed".as_ref(),
            path.as_deref(),
            extensions.as_deref(),
            &folder,
        );
        let aed = aed.map_err(|_| io::Error::from(io::ErrorKind::NotFound))?;
        let mut command = std::process::Command::new(aed);
        command.args(["apply", "script.js"]).current_dir(&folder);
        let output = command.stdin(std::process::Stdio::inherit()).output()?;
        Ok((output, fs::read_to_string(folder.join(file))?))
    };
    let changed = change();
    let _ = fs::remove_dir_all(&folder);
    let (output, code) = changed.map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Error::new(ErrorCode::Tool, "--patch needs aed"),
        _ => failed(error),
    })?;
    if output.status.success() {
        return Ok(code);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said
        .lines()
        .filter(|line| !line.starts_with("nothing written"));
    let said: Vec<&str> = said.take_while(|line| !line.contains("kept; ")).collect();
    Err(Error::usage(format!(
        "the edits do not fit script {}, so nothing has run\n{}",
        kept.number,
        said.join("\n")
    )))
}

#[derive(Default)]
pub struct Journal {
    before: Vec<Call>,
    file: Option<File>,
    pub reused: Vec<u64>,
}

impl Journal {
    pub fn find(&mut self, key: u64) -> Option<u64> {
        match self.before.iter().position(|call| call.key == key) {
            Some(at) => Some(self.before.remove(at).run),
            None => {
                self.close();
                None
            }
        }
    }

    pub fn close(&mut self) {
        self.before.clear();
    }

    pub fn add(&mut self, key: u64, run: u64) {
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{key} {run}");
        }
    }
}
