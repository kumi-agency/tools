use std::ffi::OsString;
use std::io::{self, IsTerminal, Read};
use std::path::Path;

use ard::model::{Error, ErrorCode};
use ard::notes::Item;
use ard::reader::on_one_line;
use serde::Deserialize;

use crate::entries::{Draft, Kind};

const NOTE: &str = "note";
const MAX_INPUT: u64 = 10 * 1024 * 1024;

pub enum Id {
    Entry(u64),
    Note(String),
}

impl Id {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let number = text.strip_prefix('n').unwrap_or(text);
        let is_number = number.bytes().all(|byte| byte.is_ascii_digit());
        match number.parse::<u64>() {
            Ok(id) if is_number && number.len() == text.len() => Ok(Self::Entry(id)),
            Ok(id) if is_number => Ok(Self::Note(format!("n{id}"))),
            _ => Err(usage(format!(
                "'{}' is no number of an entry, such as 4, or of a note, such as n12",
                on_one_line(text)
            ))),
        }
    }
}

pub struct Given<T> {
    pub line: Option<usize>,
    pub run: Option<u64>,
    pub what: T,
}

impl<T> Given<T> {
    pub fn failed(&self, error: Error) -> Error {
        match self.line {
            Some(n) => Error {
                message: format!("line {n}, so nothing was noted: {}", error.message),
                ..error
            },
            None => error,
        }
    }

    pub fn unproven(&self, error: Error) -> Error {
        match self.line {
            Some(_) => self.failed(error),
            None => Error {
                message: format!("nothing was noted: {}", error.message),
                ..error
            },
        }
    }
}

#[derive(Default)]
pub struct Input {
    pub entries: Vec<Given<Draft>>,
    pub notes: Vec<Given<Item>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    kind: Option<String>,
    text: String,
    replace: Option<String>,
    path: Option<String>,
    symbol: Option<String>,
    line: Option<usize>,
    start: Option<usize>,
    end: Option<usize>,
    run: Option<u64>,
}

fn usage(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Usage, message)
}

fn kinds() -> String {
    let names = Kind::ALL.map(Kind::name).join(", ");
    format!("{names} and {NOTE}")
}

impl Input {
    pub fn parse(
        args: &[OsString],
        replace: Option<&str>,
        line: Option<usize>,
        run: Option<u64>,
    ) -> Result<Self, Error> {
        let words: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
        let words = words.ok_or_else(|| usage("an argument is no plain text"))?;
        if words == ["-"] && replace.is_none() {
            if line.is_some() || run.is_some() {
                return Err(usage(
                    "with '-', 'line' and 'run' belong to the JSON of each entry or note",
                ));
            }
            return Self::parse_lines(&standard_input()?);
        }
        let replace = replace.map(Id::parse).transpose()?;
        let first = words.first().copied().unwrap_or_default();
        let kind = Kind::of(first).filter(|_| words.len() > 1);
        let is_note = first == NOTE && words.len() > 1;
        let rest = &args[usize::from(is_note || kind.is_some())..];
        let mut input = Self::default();
        let note = |item| Given {
            line: None,
            run,
            what: Item { line, ..item },
        };
        match (replace, kind) {
            (Some(Id::Note(id)), None) => {
                let item = Item::parse(&with_text(rest)?, Some(&id))?;
                input.notes.push(note(item));
            }
            (None, None) if is_note => {
                let item = Item::parse(&with_text(rest)?, None)?;
                input.notes.push(note(item));
            }
            (Some(Id::Note(id)), Some(_)) => {
                return Err(usage(format!(
                    "{id} is a note, and cannot become a '{first}'"
                )));
            }
            (Some(Id::Entry(id)), None) if is_note => {
                return Err(usage(format!(
                    "{id} is no note, and cannot become one; to replace a note, give its number, \
                     such as n{id}"
                )));
            }
            (None, None) => return Err(without_kind(&words)),
            (replace, kind) => {
                if line.is_some() {
                    return Err(usage("--line is for notes about a symbol"));
                }
                let text = match words[words.len() - rest.len()..] {
                    ["-"] => standard_input()?,
                    [text] => text.to_owned(),
                    _ => return Err(usage("the text has to be one argument, in quotes")),
                };
                let replace = match replace {
                    Some(Id::Entry(id)) => Some(id),
                    _ => None,
                };
                let draft = Draft {
                    kind,
                    text,
                    replace,
                    run: None,
                };
                input.entries.push(Given {
                    line: None,
                    run,
                    what: draft,
                });
            }
        }
        Ok(input)
    }

    fn parse_lines(text: &str) -> Result<Self, Error> {
        let mut input = Self::default();
        let mut can_go_on = false;
        for (index, line) in text.lines().enumerate() {
            let n = index + 1;
            let line = line.trim_end();
            let fails =
                |message: String| usage(format!("line {n}, so nothing was noted: {message}"));
            if line.is_empty() {
                continue;
            }
            if can_go_on
                && line.starts_with([' ', '\t'])
                && let Some(Given { what: draft, .. }) = input.entries.last_mut()
            {
                draft.text.push('\n');
                draft.text += line.trim_start();
                continue;
            }
            if line.starts_with('{') {
                can_go_on = false;
                let object: Object = serde_json::from_str(line)
                    .map_err(|error| fails(format!("it is no entry or note: {error}")))?;
                object
                    .add_to(&mut input, n)
                    .map_err(|error| fails(error.message))?;
                continue;
            }
            let (name, rest) = line.split_once(':').unwrap_or_default();
            let Some(kind) = Kind::of(name.trim()) else {
                return Err(fails(match name.trim() == NOTE {
                    true => "a note is an object, such as {\"path\":\"src/a.rs\",\"symbol\":\
                             \"open_file\",\"text\":\"...\"}"
                        .to_owned(),
                    false => format!(
                        "it does not start with 'rule:', 'decision:', 'failed:' or 'next:', and is \
                         no JSON of a note; a line that goes on with the text of the one before \
                         starts with a space: {}",
                        ard::budget::elide_middle(&on_one_line(line), 60)
                    ),
                }));
            };
            can_go_on = true;
            let draft = Draft {
                kind: Some(kind),
                text: rest.trim().to_owned(),
                replace: None,
                run: None,
            };
            input.entries.push(Given {
                line: Some(n),
                run: None,
                what: draft,
            });
        }
        match input.entries.is_empty() && input.notes.is_empty() {
            true => Err(usage("standard input has no entries or notes")),
            false => Ok(input),
        }
    }
}

impl Object {
    fn add_to(self, input: &mut Input, n: usize) -> Result<(), Error> {
        let replace = self.replace.as_deref().map(Id::parse).transpose()?;
        let kind = match self.kind.as_deref() {
            None | Some(NOTE) => None,
            Some(name) => Some(Kind::of(name).ok_or_else(|| {
                let name = on_one_line(name);
                usage(format!("there is no kind '{name}', only {}", kinds()))
            })?),
        };
        let numbers = [self.line, self.start, self.end];
        let has_place =
            self.path.is_some() || self.symbol.is_some() || numbers.iter().any(Option::is_some);
        let is_entry = kind.is_some() || matches!(replace, Some(Id::Entry(_)));
        if is_entry && (has_place || matches!(replace, Some(Id::Note(_)))) {
            return Err(usage(
                "only a note has a place in a file, or a number such as n12",
            ));
        }
        if is_entry {
            let draft = Draft {
                kind,
                text: self.text,
                replace: match replace {
                    Some(Id::Entry(id)) => Some(id),
                    _ => None,
                },
                run: None,
            };
            input.entries.push(Given {
                line: Some(n),
                run: self.run,
                what: draft,
            });
        } else {
            let item = Item {
                path: self.path,
                symbol: self.symbol,
                line: self.line,
                start: self.start,
                end: self.end,
                text: self.text,
                replace: match replace {
                    Some(Id::Note(id)) => Some(id),
                    _ => None,
                },
                run: None,
            };
            input.notes.push(Given {
                line: Some(n),
                run: self.run,
                what: item,
            });
        }
        Ok(())
    }
}

fn without_kind(words: &[&str]) -> Error {
    let first = words.first().copied().unwrap_or_default();
    let file = first.split(':').next().unwrap_or_default();
    if words.len() > 1 && Path::new(file).is_file() {
        let args = ["aho", "add", NOTE]
            .into_iter()
            .chain(words.iter().copied());
        let args: Vec<OsString> = args.map(OsString::from).collect();
        let command = ard::resume::command_line(&args).unwrap_or_default();
        return usage(format!(
            "a note about a file starts with its kind: {command}"
        ));
    }
    if first == NOTE || Kind::of(first).is_some() {
        return usage(format!(
            "the text is missing, as in 'aho add {first} \"TEXT\"'"
        ));
    }
    usage(format!(
        "the kind is missing, as in 'aho add next \"TEXT\"'; there are {}",
        kinds()
    ))
}

fn with_text(args: &[OsString]) -> Result<Vec<OsString>, Error> {
    match args {
        [place @ .., text] if text == "-" => Ok([place, &[standard_input()?.into()]].concat()),
        _ => Ok(args.to_vec()),
    }
}

fn standard_input() -> Result<String, Error> {
    if io::stdin().is_terminal() {
        return Err(usage(
            "standard input is a terminal; pass the text with <<'AHO'",
        ));
    }
    let mut text = String::new();
    let read = io::stdin().take(MAX_INPUT + 1).read_to_string(&mut text);
    read.map_err(|error| {
        let message = format!("cannot read standard input: {error}");
        Error::new(ErrorCode::Io, message)
    })?;
    match text.len() as u64 > MAX_INPUT {
        true => Err(usage(
            "standard input has over 10 MB, which cannot be entries",
        )),
        false => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_that_of_an_entry_or_of_a_note() {
        assert!(matches!(Id::parse("4"), Ok(Id::Entry(4))));
        assert!(matches!(Id::parse("n12"), Ok(Id::Note(id)) if id == "n12"));
        for text in ["", "n", "x", "-1", "+1", "n1x", "nn1", "4 "] {
            assert!(Id::parse(text).is_err(), "{text}");
        }
    }
}
