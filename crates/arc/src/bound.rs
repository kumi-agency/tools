use std::collections::BTreeMap;
use std::env;
use std::path::{Component, Path, PathBuf, is_separator};
use std::process::{Command, Stdio};

use ash::session::is_name;
use ash::text::{Text, command_line};
use serde::Deserialize;

use crate::caller;
use crate::model::{Error, ErrorCode};

const ALL: &str = "all";

#[derive(Debug, PartialEq, Eq)]
pub struct Local {
    pub path: PathBuf,
    pub note: Option<String>,
}

pub fn local(given: &Path, session: Option<&str>) -> Result<Local, Error> {
    let mut parts = given.components();
    let first = match parts.next() {
        Some(Component::Normal(first)) => first.to_str(),
        _ => None,
    };
    let Some(name) = first.and_then(name_in) else {
        return Ok(Local {
            path: given.to_owned(),
            note: None,
        });
    };
    let first = format!("@{name}");
    let is_here = Path::new(&first).symlink_metadata().is_ok();
    let literal = format!("./{}", given.display());
    let Local { path: dir, note } = find(name, &literal, session)?;
    if is_here {
        return Err(Error::usage(format!(
            "'{first}' is the name of {}, and there is something called that here, too\nfor the \
             latter: {literal}",
            dir.display()
        )));
    }
    check_there(name, &dir)?;
    let mut path = dir;
    path.extend(parts);
    let last = given.as_os_str().as_encoded_bytes().last();
    if last.is_some_and(|byte| is_separator(char::from(*byte))) {
        path.push("");
    }
    Ok(Local { path, note })
}

pub fn name_in(part: &str) -> Option<&str> {
    let name = part.strip_prefix('@')?;
    (is_name(name) && name != ALL).then_some(name)
}

pub fn directory_of(name: &str, literal: &str, session: Option<&str>) -> Result<Local, Error> {
    let found = find(name, literal, session)?;
    check_there(name, &found.path)?;
    Ok(found)
}

fn find(name: &str, literal: &str, session: Option<&str>) -> Result<Local, Error> {
    match directory(name, session) {
        Ok((path, note)) => Ok(Local { path, note }),
        Err(error) if error.code == ErrorCode::NotFound => {
            let message = format!("{error}\nif '@{name}' is no name but a path: {literal}");
            Err(Error::new(error.code, message))
        }
        Err(error) => Err(error),
    }
}

fn check_there(name: &str, dir: &Path) -> Result<(), Error> {
    if dir.is_absolute() && dir.is_dir() {
        return Ok(());
    }
    let message = format!("'@{name}' is the name of {}, which is gone", dir.display());
    Err(Error::new(ErrorCode::Directory, message))
}

fn directory(name: &str, session: Option<&str>) -> Result<(PathBuf, Option<String>), Error> {
    if !is_installed() {
        let message = format!("'@{name}' is a name of 'ash bind', and there is no ash on the PATH");
        return Err(Error::new(ErrorCode::NotFound, message));
    }
    let here = Known::ask(None)?;
    let own = caller::own(session, |name| env::var_os(name))?;
    let Some((id, source)) = own.filter(|(id, _)| *id != here.session) else {
        let dir = here.names.get(name).cloned();
        return Ok((dir.ok_or_else(|| here.unknown(name, None))?, None));
    };
    let own = Known::ask(Some(&id))?;
    let other = &here.session;
    match (own.names.get(name), here.names.get(name)) {
        (Some(dir), Some(there)) if dir != there => {
            let (dir_shown, there) = (dir.display(), there.display());
            if source != "--session" {
                return Err(Error::usage(format!(
                    "'@{name}' is {dir_shown} in session {id}, which {source} names, and {there} \
                     in session {other}, which ash uses here\nto choose one: --session {id} or \
                     --session {other}"
                )));
            }
            let note = format!(
                "@{name} is {dir_shown} in session {id}; ash uses session {other} here, where it \
                 is {there}"
            );
            Ok((dir.clone(), Some(note)))
        }
        (Some(dir), _) => Ok((dir.clone(), None)),
        (None, Some(there)) => {
            let bind = bind(name, &there.to_string_lossy(), Some(&id));
            let message = format!(
                "no directory has the name '{name}' in session {id}, which {source} names{}\nash \
                 uses session {other} here, where it is {}\nto use that one: --session \
                 {other}\nto give it the name in session {id}, too: {bind}",
                own.others(),
                there.display()
            );
            Err(Error::new(ErrorCode::NotFound, message))
        }
        (None, None) => Err(own.unknown(name, Some(&here))),
    }
}

fn is_installed() -> bool {
    let output = Command::new("ash")
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let said = output.map(|output| output.stdout).unwrap_or_default();
    let version = said.strip_prefix(b"ash ");
    version.is_some_and(|version| version.first().is_some_and(u8::is_ascii_digit))
}

fn bind(name: &str, dir: &str, session: Option<&str>) -> String {
    let session = session.map(|id| format!("--session={id}"));
    let words = ["ash", "bind", name, dir].map(str::to_owned);
    command_line(&words.into_iter().chain(session).collect::<Vec<_>>())
}

struct Known {
    session: String,
    is_given: bool,
    names: BTreeMap<String, PathBuf>,
    lost: BTreeMap<String, Text>,
}

impl Known {
    fn ask(session: Option<&str>) -> Result<Self, Error> {
        let option = session.map(|id| format!("--session={id}"));
        let output = Command::new("ash")
            .args(["status", "--json"])
            .args(&option)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let failed = |why: String| {
            let message = format!("ash cannot say which names there are: {why}");
            Error::new(ErrorCode::State, message)
        };
        let output = output.map_err(|error| failed(error.to_string()))?;
        Self::read(&output.stdout, session.is_some()).map_err(failed)
    }

    fn read(answer: &[u8], is_given: bool) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Answer {
            data: Option<Data>,
            error: Option<Problem>,
        }
        #[derive(Deserialize)]
        struct Data {
            session: String,
            slots: Vec<Slot>,
            #[serde(default)]
            expired: Option<Expired>,
        }
        #[derive(Deserialize)]
        struct Slot {
            name: String,
            dir: PathBuf,
        }
        #[derive(Deserialize)]
        struct Expired {
            #[serde(default)]
            slots: BTreeMap<String, Text>,
        }
        #[derive(Deserialize)]
        struct Problem {
            message: String,
        }
        let odd = |why: &str| format!("arc does not understand its answer ({why})");
        let answer: Answer =
            serde_json::from_slice(answer).map_err(|error| odd(&error.to_string()))?;
        if let Some(problem) = answer.error {
            return Err(problem.message);
        }
        let data = answer.data.ok_or_else(|| odd("it is empty"))?;
        let slots = data.slots.into_iter();
        Ok(Self {
            session: data.session,
            is_given,
            names: slots.map(|slot| (slot.name, slot.dir)).collect(),
            lost: data.expired.map(|it| it.slots).unwrap_or_default(),
        })
    }

    fn others(&self) -> String {
        let names: Vec<String> = self.names.keys().map(|name| format!("@{name}")).collect();
        match names.is_empty() {
            true => "; there is none".to_owned(),
            false => format!("; there is {}", names.join(", ")),
        }
    }

    fn unknown(&self, name: &str, here: Option<&Self>) -> Error {
        let id = &self.session;
        let given = self.is_given.then_some(&**id);
        let mut message = match self.lost.get(name) {
            Some(dir) => format!(
                "session {id} of ash has expired, and with it the name '{name}'\nto give it \
                 again: {}",
                bind(name, &dir.shown(), given)
            ),
            None => format!(
                "no directory has the name '{name}' in session {id} of ash{}\nto give it to one: \
                 {}",
                self.others(),
                bind(name, "DIR", given)
            ),
        };
        if let Some(here) = here {
            message += &format!(
                "\nash uses session {} here, which does not have it either{}",
                here.session,
                here.others()
            );
        }
        Error::new(ErrorCode::NotFound, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usual_path_stays_as_it_is() {
        for path in [
            ".", "-", "", "a/@web", "./@web/a", "../@web", "/@web", "a@web", "~/@web", "@",
            "@Web/a", "@12", "@all/a", "@-web", "@a.rs", "@web:a",
        ] {
            let found = local(Path::new(path), None).unwrap();
            assert_eq!(found.path, Path::new(path));
            assert_eq!(found.note, None);
        }
    }

    #[test]
    fn an_answer_of_ash_is_read() {
        let answer = r#"{"schema":1,"ok":true,"command":"status","data":{"session":"x","cwd":null,
            "slots":[{"name":"web","dir":"/w","env":["PORT"],"env_files":[]}],
            "expired":{"cwd":null,"env":[],"slots":{"api":"/a"},"stopped":[],"ttl_ms":1}},
            "truncated":false,"next":null,"error":null}"#;
        let known = Known::read(answer.as_bytes(), false).unwrap();
        assert_eq!(known.session, "x");
        assert_eq!(known.names["web"], Path::new("/w"));
        assert_eq!(known.lost["api"].shown(), "/a");
        let error = r#"{"data":null,"error":{"code":"session","message":"it is damaged"}}"#;
        let failed = |answer: &str| Known::read(answer.as_bytes(), false).err().unwrap();
        assert_eq!(failed(error), "it is damaged");
        for odd in ["", "x", "{}", r#"{"data":{"session":"x"}}"#] {
            assert!(failed(odd).contains("does not understand"), "{odd}");
        }
    }
}
