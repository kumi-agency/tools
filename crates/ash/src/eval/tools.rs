use std::collections::VecDeque;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::value::RawValue;

use super::host::Failure;
use super::names::{self, Known, Names};
use crate::capture::stream_log;
use crate::fold;
use crate::model::{Error, ErrorCode};
use crate::output::Target;
use crate::protocol::Status;
use crate::targets::Place;
use crate::text::Text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Ard,
    Aed,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ard => "ard",
            Self::Aed => "aed",
        }
    }

    fn version(self, command: &str) -> &'static str {
        match (self, command) {
            (Self::Ard, "parse") | (Self::Aed, "write") => "0.5.0",
            _ => "0.1.0",
        }
    }

    pub fn command(self, words: Vec<Text>) -> Vec<Text> {
        let mut words = VecDeque::from(words);
        if words
            .front()
            .is_some_and(|word| *word == self.name().into())
        {
            words.pop_front();
        }
        let end = words.iter().position(|word| *word == "--".into());
        let given = words.iter().position(|word| *word == "--json".into());
        if let Some(given) = given.filter(|given| end.is_none_or(|end| *given < end)) {
            words.remove(given);
        }
        words.push_front("--json".into());
        words.push_front(self.name().into());
        words.into()
    }

    pub fn answer(
        self,
        command: &str,
        target: &Target,
        place: &Place,
        scope: &Scope,
    ) -> Result<String, Failure> {
        let name = self.name();
        let version = self.version(command);
        let needs = format!("ash.{name} needs {name} {version} or newer");
        let failure = |code, message: String| Failure {
            log: Some(target.log.clone()),
            ..Failure::from(Error::new(code, message))
        };
        let outcome = &target.outcome;
        match outcome.status {
            Status::Exited => {}
            Status::SpawnError => {
                let why = outcome.notes.join("; ");
                let message = format!(
                    "{needs}: {why}\nto install it: https://github.com/kumi-agency/tools/tree/main/crates/{name}"
                );
                return Err(failure(ErrorCode::Tool, message));
            }
            _ => {
                let message = format!("{name} did not end by itself: {}", target.end());
                return Err(failure(ErrorCode::Tool, message));
            }
        }
        let text = fs::read(stream_log(&target.log, "out")).unwrap_or_default();
        let Ok(answer) = serde_json::from_slice::<Answer>(&text) else {
            let said = ["err", "out"].map(|stream| first_line(&stream_log(&target.log, stream)));
            let said = said.into_iter().flatten().next().unwrap_or_default();
            let message = format!("{needs}, but the {name} on PATH answers: {said}");
            return Err(failure(ErrorCode::Tool, message));
        };
        let is_older = match (command, &answer.error) {
            ("parse", Some(_)) => answer.command == Some("read"),
            ("write", Some(error)) => error.message.starts_with("unrecognized subcommand"),
            _ => false,
        };
        if is_older {
            let message = format!("{needs}, and the {name} on PATH is older");
            return Err(failure(ErrorCode::Tool, message));
        }
        if let Some(error) = answer.error {
            return Err(Failure {
                code: error.code,
                message: format!("{name}: {}", error.message),
                log: Some(target.log.clone()),
                data: answer.data.map(|data| data.get().to_owned()),
            });
        }
        let data = answer.data.map_or("null", RawValue::get);
        if self == Self::Aed {
            scope.confirm(data, place)?;
        }
        let Some(rest) = data.strip_suffix('}').filter(|_| answer.truncated) else {
            return Ok(data.to_owned());
        };
        let comma = if rest.trim_end().ends_with('{') {
            ""
        } else {
            ","
        };
        let next = answer.next.map_or("null", RawValue::get);
        Ok(format!("{rest}{comma}\"truncated\":true,\"next\":{next}}}"))
    }
}

fn first_line(log: &Path) -> Option<String> {
    let (text, _) = fold::plain_end(log, 1 << 16).ok()?;
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    Some(fold::cut(line, 300))
}

#[derive(Deserialize)]
pub struct Answer<'a> {
    #[serde(default)]
    command: Option<&'a str>,
    #[serde(borrow)]
    pub data: Option<&'a RawValue>,
    truncated: bool,
    #[serde(borrow)]
    next: Option<&'a RawValue>,
    pub error: Option<Problem>,
}

impl Answer<'_> {
    pub fn changed(&self) -> Vec<ChangedFile> {
        let data = self.data.map_or("null", RawValue::get);
        serde_json::from_str(data).map_or(Vec::new(), |Changed { files, .. }| files)
    }
}

#[derive(Deserialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

pub enum Refused {
    Edit(Box<(String, Failure)>),
    Other(Failure),
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Self::Other(failure)
    }
}

pub struct Scope {
    paths: Vec<PathBuf>,
    names: Known,
    current: Place,
}

const WITH_VALUE: [&str; 5] = ["--count", "--root", "--mark", "--encoding", "--max-chars"];
const WITHOUT_VALUE: [&str; 6] = [
    "--json",
    "--all",
    "--empty",
    "--regex",
    "-E",
    "--allow-generated",
];

impl Scope {
    pub fn new(paths: &[PathBuf], current: Place) -> Result<Self, Error> {
        let mut names = Names::new(&current);
        let path = |given: &PathBuf| {
            let failed = |problem| Error::usage(format!("--edit {}: {problem}", given.display()));
            let whole = names.whole(given);
            let whole = whole.map_err(|failure| failed(failure.message))?;
            resolve(&whole).map_err(failed)
        };
        let paths = paths.iter().map(path).collect::<Result<_, Error>>()?;
        Ok(Self {
            paths,
            names: names.into_known(),
            current,
        })
    }

    pub fn check(&self, words: &[Text], place: &Place) -> Result<Option<PathBuf>, Refused> {
        let files = changed_by(words);
        let here = resolve(place.dir.as_path()).unwrap_or_else(|_| place.dir.clone().into());
        let mut root = here.clone();
        let mut names = Names::new(place);
        for file in &files {
            let is_in_name =
                names::split(file.as_path()).is_some_and(|(_, rest)| !rest.as_os_str().is_empty());
            let path = match is_in_name {
                true => names.whole(file.as_path())?,
                false => place.dir.as_path().join(file.as_path()),
            };
            let problem =
                |problem| Error::new(ErrorCode::Edit, format!("{}: {problem}", file.shown()));
            let real = resolve(&path).map_err(problem).map_err(Failure::from)?;
            if self.holds(&real) {
                while !is_in_name && !real.starts_with(&root) && root.pop() {}
                continue;
            }
            let shown = self.shown(file.as_path(), &path, &real);
            let option = crate::text::command_line(&["--edit".into(), shown]);
            let message = match self.paths.is_empty() {
                true => format!(
                    "a script only changes files that the command line of ash names; add {option}"
                ),
                false => format!(
                    "{} is none of the files of --edit, so nothing was changed; add {option}",
                    file.shown()
                ),
            };
            let failure = Error::new(ErrorCode::Edit, message).into();
            return Err(Refused::Edit(Box::new((option, failure))));
        }
        let has_root = words.iter().any(|word| word.shown().starts_with("--root"));
        Ok(Some(root).filter(|root| *root != here && !has_root))
    }

    fn shown(&self, given: &Path, path: &Path, real: &Path) -> PathBuf {
        if let Some((name, _)) = names::split(given) {
            let is_as_before = self.names.get(name).is_none_or(|dir| path.starts_with(dir));
            let whole = || Names::new(&self.current).whole(given).ok();
            let is_same = |whole: PathBuf| resolve(&whole).as_deref() == Ok(real);
            if is_as_before && whole().is_some_and(is_same) {
                return given.to_owned();
            }
        }
        let current = self.current.dir.as_path();
        let shown = path.strip_prefix(current).unwrap_or(path);
        match shown.as_os_str().as_encoded_bytes() {
            [b'@' | b'-', ..] => Path::new(".").join(shown),
            _ => shown.to_owned(),
        }
    }

    fn confirm(&self, data: &str, place: &Place) -> Result<(), Failure> {
        let Ok(Changed { files, undo }) = serde_json::from_str(data) else {
            return Ok(());
        };
        for file in files.iter().filter(|file| file.outcome == "written") {
            let path = file.resolved_path.as_ref().unwrap_or(&file.path);
            let path = place.dir.as_path().join(path);
            if !resolve(&path).is_ok_and(|real| self.holds(&real)) {
                let undo = undo.map_or(String::new(), |undo| {
                    let command = crate::text::command_line(&undo);
                    let dir = place.dir.shown();
                    format!("\nto take it back, in {dir}: {command}")
                });
                let message = format!(
                    "aed has changed {}, which is none of the files of --edit{undo}",
                    path.display()
                );
                return Err(Error::new(ErrorCode::Edit, message).into());
            }
        }
        Ok(())
    }

    fn holds(&self, real: &Path) -> bool {
        self.paths.iter().any(|path| real.starts_with(path))
    }
}

#[derive(Deserialize)]
struct Changed {
    #[serde(default)]
    files: Vec<ChangedFile>,
    undo: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct ChangedFile {
    pub path: PathBuf,
    pub resolved_path: Option<PathBuf>,
    pub outcome: String,
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub removed: u64,
}

fn changed_by(words: &[Text]) -> Vec<Text> {
    let mut words = words.iter().skip(1);
    let (mut plain, mut files) = (Vec::new(), Vec::new());
    while let Some(word) = words.next() {
        let shown = word.shown();
        if shown == "--" {
            plain.extend(words.by_ref().cloned());
        } else if WITH_VALUE.contains(&&*shown) {
            words.next();
        } else if shown == "--file" {
            files.extend(words.next().cloned());
        } else if let Some(file) = shown.strip_prefix("--file=") {
            files.push(file.into());
        } else {
            let name = shown.split_once('=').map(|(name, _)| name);
            let is_option = WITHOUT_VALUE.contains(&&*shown)
                || name.is_some_and(|name| WITH_VALUE.contains(&name));
            if !is_option {
                plain.push(word.clone());
            }
        }
    }
    let command = plain.first().map(|word| word.shown().into_owned());
    let others = match command.as_deref() {
        None | Some("diff" | "skills" | "help" | "--help" | "-h" | "--version" | "-V") => {
            return Vec::new();
        }
        Some("replace") => 3,
        Some("retry" | "undo") => 2,
        _ => 1,
    };
    files.extend(plain.into_iter().skip(others));
    files
}

fn resolve(path: &Path) -> Result<PathBuf, String> {
    match fs::canonicalize(path) {
        Ok(real) => return Ok(real),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    if fs::symlink_metadata(path).is_ok() {
        return Err("a symbolic link to something that does not exist".to_owned());
    }
    match (path.components().next_back(), path.parent()) {
        (Some(Component::Normal(name)), Some(parent)) => Ok(resolve(parent)?.join(name)),
        _ => Err("no such directory".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_of_a_command_are_found() {
        for (line, files) in [
            ("aed --json apply a.rs b.rs", "a.rs b.rs"),
            ("aed --json apply --root .. --file c.rs a.rs", "c.rs a.rs"),
            ("aed --json replace --all old new a.rs b.rs", "a.rs b.rs"),
            ("aed --json write --empty a.rs", "a.rs"),
            ("aed --json replace -E old new --count 2 a.rs", "a.rs"),
            ("aed --json replace --count=2 -old --new a.rs", "a.rs"),
            ("aed --json replace -- --all --root a.rs", "a.rs"),
            ("aed --json retry k3f9m a.rs", "a.rs"),
            ("aed --json undo k3f9m a.rs --file=b.rs", "b.rs a.rs"),
            ("aed --json diff a.rs", ""),
            ("aed --json skills apply", ""),
            ("aed --json rename a.rs b.rs", "a.rs b.rs"),
            ("aed --json apply --later x a.rs", "--later x a.rs"),
        ] {
            let words: Vec<Text> = line.split(' ').map(Text::from).collect();
            let found = changed_by(&words);
            let found: Vec<_> = found.iter().map(Text::shown).collect();
            assert_eq!(found.join(" "), files, "{line}");
        }
    }

    #[test]
    fn a_command_asks_for_json_once() {
        for (given, command) in [
            ("symbol open", "ard --json symbol open"),
            ("ard symbol open --json", "ard --json symbol open"),
            ("search -- --json", "ard --json search -- --json"),
        ] {
            let words = given.split(' ').map(Text::from).collect();
            let found = Tool::Ard.command(words);
            let found: Vec<_> = found.iter().map(Text::shown).collect();
            assert_eq!(found.join(" "), command);
        }
    }
}
