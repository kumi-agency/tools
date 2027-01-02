pub mod files;
pub mod forward;
pub mod jobs;
pub mod node;
pub mod report;
pub mod several;
pub mod unpushed;
pub mod upgrade;

use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use arc::bound;
use arc::caller::caller;
use arc::client::{Connection, How, Peer, connect};
use arc::config::{Node, Nodes};
use arc::files::{cannot_use, canonical};
use arc::model::{Envelope, Error, ErrorCode, exit};
use arc::names::{name_of, own_place};
use arc::pushed::Here;
use arc::request;
use serde::Serialize;

pub struct Context {
    pub is_json: bool,
    pub max_chars: Option<NonZeroUsize>,
    pub session: Option<String>,
    pub current: PathBuf,
    pub rest_of_run: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Place {
    pub path: String,
    pub name: Option<String>,
    pub named: Option<PathBuf>,
}

impl Context {
    pub fn here(&self) -> Result<Here, Error> {
        let session = caller(self.session.as_deref(), &self.current)?.session;
        Here::new(&self.current, session)
    }

    pub fn place(&self, given: &str) -> Result<Place, Error> {
        let Some((first, rest)) = name_of(given) else {
            return Ok(Place {
                path: given.to_owned(),
                ..Place::default()
            });
        };
        let dir = match bound::name_in(first) {
            None => self.here()?.top,
            Some(name) => {
                let literal = format!("./{given}");
                let found = bound::directory_of(name, &literal, self.session.as_deref())?;
                if let Some(note) = &found.note {
                    self.note(note);
                }
                canonical(&found.path).map_err(|error| cannot_use(&found.path, &error))?
            }
        };
        let client = caller(self.session.as_deref(), &self.current)?.client;
        Ok(Place {
            path: own_place(&dir, &client) + rest,
            name: Some(first.to_owned()),
            named: Some(dir),
        })
    }

    pub fn words(&self) -> Vec<String> {
        let session = self.session.iter();
        let session = session.flat_map(|id| ["--session".to_owned(), id.clone()]);
        std::iter::once("arc".to_owned()).chain(session).collect()
    }

    pub fn command(&self, rest: &str) -> String {
        format!("{} {rest}", self.words().join(" "))
    }

    pub fn local(&self, given: &Path) -> Result<PathBuf, Error> {
        let local = bound::local(given, self.session.as_deref())?;
        if let Some(note) = &local.note {
            self.note(note);
        }
        Ok(local.path)
    }

    pub fn request(&self, name: &str, node: &Node) -> Result<request::Context, Error> {
        Ok(request::Context {
            node: name.to_owned(),
            workdir: node.workdir().to_owned(),
            caller: caller(self.session.as_deref(), &self.current)?,
            words: self.words(),
            is_json: self.is_json,
            max_chars: self.max_chars.map(NonZeroUsize::get),
            names: Vec::new(),
        })
    }

    pub fn respond(&self, command: &'static str, data: impl Serialize, text: String) -> Response {
        self.respond_with(command, true, data, text)
    }

    pub fn respond_with(
        &self,
        command: &'static str,
        ok: bool,
        data: impl Serialize,
        text: String,
    ) -> Response {
        match self.is_json {
            true => Response::json(&Envelope::new(command, ok, data), 0),
            false => Response::said(text),
        }
    }

    pub fn connect(&self, name: &str, node: &Node, how: How) -> Result<Connection, Error> {
        let (connection, note) = connect(&Peer { name, node }, how)?;
        if let Some(note) = note {
            self.note(&note);
        }
        Ok(connection)
    }

    pub fn note(&self, note: &str) {
        let _ = writeln!(io::stderr(), "[arc] {note}");
    }
}

pub struct Response {
    pub out: String,
    pub error: String,
    pub exit: i32,
}

impl Response {
    pub fn said(text: String) -> Self {
        Self {
            out: text,
            error: String::new(),
            exit: 0,
        }
    }

    pub fn json(envelope: &Envelope<impl Serialize>, exit: i32) -> Self {
        Self {
            exit,
            ..Self::said(envelope.to_json() + "\n")
        }
    }

    pub fn refused(command: Option<&'static str>, error: Error, is_json: bool) -> Self {
        if is_json {
            return Self::json(&Envelope::failure(command, error), exit::FAILURE);
        }
        let nothing = match command {
            Some("run" | "start") => "nothing was run: ",
            _ => "",
        };
        Self {
            error: format!("[arc] {nothing}{error}\n"),
            exit: exit::FAILURE,
            ..Self::said(String::new())
        }
    }

    pub fn print(self) -> ExitCode {
        let _ = io::stdout().write_all(self.out.as_bytes());
        let _ = io::stderr().write_all(self.error.as_bytes());
        std::process::exit(self.exit)
    }
}

pub fn at(name: &str) -> impl Fn(Error) -> Error {
    let name = name.to_owned();
    move |error| {
        let kind = match error.code {
            ErrorCode::Unreachable => "unreachable: ",
            _ => "",
        };
        Error::new(error.code, format!("{name}: {kind}{error}"))
    }
}

pub fn find(name: &str) -> Result<Node, Error> {
    Nodes::load()?.find(name).cloned()
}
