use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ash::text::Text;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::Error;

pub const MAX_SIZE: usize = 1 << 20;
const UNNAMED: &str = "script";
const INTERPRETERS: [(&str, &str); 11] = [
    ("sh", "sh"),
    ("bash", "bash"),
    ("zsh", "zsh"),
    ("fish", "fish"),
    ("py", "python3"),
    ("js", "node"),
    ("mjs", "node"),
    ("cjs", "node"),
    ("rb", "ruby"),
    ("pl", "perl"),
    ("lua", "lua"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    pub name: Text,
    pub content: Text,
    pub interpreter: Option<String>,
    pub args: Vec<Text>,
}

impl Script {
    pub fn new(name: Option<&OsStr>, content: Vec<u8>, args: Vec<Text>) -> Result<Self, Error> {
        let shown = name.map_or("the script".into(), |name| name.to_string_lossy());
        if content.len() > MAX_SIZE {
            return Err(Error::usage(format!(
                "{shown} is larger than 1 MB; to copy it to the node, use arc push"
            )));
        }
        if content.contains(&0) {
            return Err(Error::usage(format!(
                "{shown} is no script but a program; copy it to the node with arc push, and run \
                 it there"
            )));
        }
        let first = content.split(|byte| *byte == b'\n').next();
        let first = first.unwrap_or_default();
        let interpreter = if first.starts_with(b"#!") {
            if first.ends_with(b"\r") {
                return Err(Error::usage(format!(
                    "{shown} has the line ends of Windows, so its first line names a program that \
                     does not exist"
                )));
            }
            None
        } else {
            Some(interpreter(name.map(Path::new)).ok_or_else(|| {
                Error::usage(format!(
                    "nothing says what runs {shown}; begin it with a line such as \
                     #!/usr/bin/env python3"
                ))
            })?)
        };
        Ok(Self {
            name: name.unwrap_or(OsStr::new(UNNAMED)).into(),
            content: OsString::from_vec(content).into(),
            interpreter,
            args,
        })
    }

    pub fn write(&self, folder: &Path) -> Result<Vec<OsString>, Error> {
        let parent = folder.parent().expect("it has a name");
        files::private_folder(parent)?;
        files::private_folder(folder)?;
        let name = Path::new(&self.name.0).file_name();
        let path: PathBuf = folder.join(name.unwrap_or(OsStr::new(UNNAMED)));
        let written = files::replace(&path, self.content.0.as_bytes())
            .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o700)));
        written.map_err(|error| files::cannot_use(&path, &error))?;
        let interpreter = self.interpreter.iter().map(OsString::from);
        let args = self.args.iter().map(|arg| arg.0.clone());
        Ok(interpreter.chain([path.into()]).chain(args).collect())
    }
}

fn interpreter(path: Option<&Path>) -> Option<String> {
    let Some(extension) = path.and_then(Path::extension) else {
        return Some("sh".to_owned());
    };
    let extension = extension.to_str()?.to_lowercase();
    let mut known = INTERPRETERS.iter();
    let known = known.find(|(name, _)| *name == extension);
    known.map(|(_, program)| (*program).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_counts_before_the_extension() {
        let of = |name: Option<&str>, content: &str| {
            let name = name.map(OsStr::new);
            let script = Script::new(name, content.into(), Vec::new());
            script.map(|script| script.interpreter)
        };
        assert_eq!(of(Some("a.py"), "x").unwrap().unwrap(), "python3");
        assert_eq!(of(Some("a.py"), "#!/bin/sh\nx").unwrap(), None);
        assert_eq!(of(Some("fix"), "x").unwrap().unwrap(), "sh");
        assert_eq!(of(None, "x").unwrap().unwrap(), "sh");
        assert_eq!(of(None, "").unwrap().unwrap(), "sh");
        for (name, content) in [
            ("a.exe", "x"),
            ("a.sh", "\0"),
            ("a.sh", "#!/bin/sh\r\nx"),
            ("a.sh", &"x".repeat(MAX_SIZE + 1)),
        ] {
            assert!(of(Some(name), content).is_err(), "{name}");
        }
    }
}
