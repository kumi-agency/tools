use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::config::Config;
use crate::lookup::lines::is_place;
use crate::model::Error;
use crate::symbol::pick;

const FILE: &str = ".py::";

struct Id<'a> {
    file: &'a str,
    name: &'a str,
}

fn split(arg: &OsStr) -> Option<Id<'_>> {
    let text = arg.to_str()?;
    let end = text.find(FILE)?;
    let (file, name) = (&text[..end + FILE.len() - 2], &text[end + FILE.len()..]);
    let name = name.split('[').next().unwrap_or(name).trim_end();
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
    (!name.is_empty() && name.chars().all(is_name)).then_some(Id { file, name })
}

pub fn as_names(args: &[OsString]) -> Option<Vec<OsString>> {
    let ids: Option<Vec<Id>> = args.iter().map(|arg| split(arg)).collect();
    let ids = ids.filter(|ids| !ids.is_empty())?;
    if ids.iter().any(|id| id.file != ids[0].file) {
        return None;
    }
    let mut names: Vec<OsString> = vec![ids[0].file.into()];
    for id in &ids {
        let name = OsString::from(format!("::{}", id.name));
        if !names[1..].contains(&name) {
            names.push(name);
        }
    }
    Some(names)
}

pub fn as_lines(args: &[OsString], config: &Config) -> Option<Result<Vec<OsString>, Error>> {
    let is_known = |arg: &OsString| split(arg).is_some() || is_place(arg);
    if !args.iter().all(is_known) || args.iter().all(|arg| is_place(arg)) {
        return None;
    }
    let line = |arg: &OsString| {
        let Some(id) = split(arg) else {
            return Ok(arg.clone());
        };
        let file = crate::names::expand_path(OsStr::new(id.file))?;
        let outline = crate::syntax::parse(PathBuf::from(&file).as_path())?;
        let name = format!("::{}", id.name);
        let found = pick(&outline, file.as_ref(), &name, None, config);
        let mut place = file;
        let found = found.map_err(|missing| missing.error)?;
        place.push(format!(":{}", found.symbol.start));
        Ok(place)
    };
    Some(args.iter().map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_a_test_is_a_file_and_a_symbol() {
        let names = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            let names = as_names(&args)?.into_iter();
            Some(
                names
                    .map(|name| name.into_string().unwrap())
                    .collect::<Vec<_>>(),
            )
        };
        let of = |args: &[&str], expected: &[&str]| {
            let expected = expected.iter().map(|name| (*name).to_owned()).collect();
            assert_eq!(names(args), Some(expected), "{args:?}");
        };
        of(&["tests/a.py::test_x"], &["tests/a.py", "::test_x"]);
        of(
            &["a.py::TestA::test_x[1::2-b.py::c]"],
            &["a.py", "::TestA::test_x"],
        );
        of(
            &[
                "@lib/a.py::test_x[ 1 ]",
                "@lib/a.py::test_x[2]",
                "@lib/a.py::test_y",
            ],
            &["@lib/a.py", "::test_x", "::test_y"],
        );
        assert_eq!(names(&["a.py::test_x", "b.py::test_x"]), None);
        assert_eq!(names(&["a.py", "test_x"]), None);
        assert_eq!(names(&["a.rs::test_x"]), None);
        assert_eq!(names(&["a.py::"]), None);
    }
}
