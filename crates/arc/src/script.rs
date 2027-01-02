use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use ash::text::Text;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::Error;

pub const MAX_SIZE: usize = 1 << 20;
const UNNAMED: &str = "script";
const INTERPRETERS: [(&str, &str); 14] = [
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
    ("ps1", POWERSHELL),
    ("bat", CMD),
    ("cmd", CMD),
];
const POWERSHELL: &str = "powershell";
const CMD: &str = "cmd";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    pub name: Text,
    pub content: Content,
    pub interpreter: Option<String>,
    pub args: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Bytes(Vec<u8>),
}

impl From<Vec<u8>> for Content {
    fn from(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) => Self::Text(text),
            Err(error) => Self::Bytes(error.into_bytes()),
        }
    }
}

impl Content {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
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
            content: content.into(),
            interpreter,
            args,
        })
    }

    #[cfg(unix)]
    pub fn write(&self, folder: &Path) -> Result<Vec<OsString>, Error> {
        use std::fs::{Permissions, set_permissions};
        use std::os::unix::fs::PermissionsExt;

        let path = self.path_in(folder)?;
        let interpreter = match self.interpreter.as_deref() {
            Some(CMD) => {
                let message = format!("only Windows can run {}", self.name.shown());
                return Err(Error::usage(message));
            }
            Some(POWERSHELL) => vec!["pwsh", "-NoProfile", "-File"],
            other => other.into_iter().collect(),
        };
        let written = files::replace(&path, self.content.as_bytes())
            .and_then(|()| set_permissions(&path, Permissions::from_mode(0o700)));
        written.map_err(|error| files::cannot_use(&path, &error))?;
        let interpreter = interpreter.into_iter().map(OsString::from);
        let args = self.args.iter().map(|arg| arg.0.clone());
        Ok(interpreter.chain([path.into()]).chain(args).collect())
    }

    #[cfg(windows)]
    pub fn write(&self, folder: &Path) -> Result<Vec<OsString>, Error> {
        let mut path = self.path_in(folder)?;
        let mut words: Vec<OsString> = match &self.interpreter {
            Some(name) => vec![name.into()],
            None => first_line(self.content.as_bytes()),
        };
        let name = words
            .first()
            .map(|name| name.to_string_lossy().to_lowercase());
        let name = name.unwrap_or_default();
        let mut content = self.content.as_bytes().to_vec();
        match name.trim_end_matches(".exe") {
            program @ (POWERSHELL | "pwsh") => {
                if path
                    .extension()
                    .is_none_or(|it| !it.eq_ignore_ascii_case("ps1"))
                {
                    path.as_mut_os_string().push(".ps1");
                }
                if !content.is_ascii() && !content.starts_with(BYTE_ORDER_MARK) {
                    content.splice(..0, BYTE_ORDER_MARK.iter().copied());
                }
                let options = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"];
                words = vec![program.into()];
                words.extend(options.map(OsString::from));
            }
            CMD => {
                content = with_carriage_returns(&content);
                words.clear();
            }
            _ => words = crate::windows::program_of_script(words),
        }
        let written = files::replace(&path, &content);
        written.map_err(|error| files::cannot_use(&path, &error))?;
        let args = self.args.iter().map(|arg| arg.0.clone());
        Ok(words.into_iter().chain([path.into()]).chain(args).collect())
    }

    fn path_in(&self, folder: &Path) -> Result<PathBuf, Error> {
        let parent = folder.parent().expect("it has a name");
        files::private_folder(parent)?;
        files::private_folder(folder)?;
        let name = Path::new(&self.name.0).file_name();
        #[cfg(windows)]
        let name = name.filter(|name| crate::windows::problem_of(name).is_none());
        Ok(folder.join(name.unwrap_or(OsStr::new(UNNAMED))))
    }
}

#[cfg(windows)]
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

#[cfg(any(windows, test))]
fn first_line(content: &[u8]) -> Vec<OsString> {
    let line = content.split(|byte| *byte == b'\n').next();
    let line = String::from_utf8_lossy(line.unwrap_or_default()).into_owned();
    let line = line.trim().strip_prefix("#!").unwrap_or_default();
    let mut words = line.split_whitespace();
    let base = |word: &str| word.rsplit(['/', '\\']).next().unwrap_or(word).to_owned();
    let mut first = words.next().map(base);
    if first.as_deref() == Some("env") {
        let is_option = |word: &&str| word.starts_with('-');
        first = words.find(|word| !is_option(word)).map(base);
    }
    let rest = words.map(str::to_owned);
    first.into_iter().chain(rest).map(OsString::from).collect()
}

#[cfg(any(windows, test))]
fn with_carriage_returns(content: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(content.len() + 64);
    for byte in content {
        if *byte == b'\n' && result.last() != Some(&b'\r') {
            result.push(b'\r');
        }
        result.push(*byte);
    }
    result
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
        assert_eq!(of(Some("a.PS1"), "x").unwrap().unwrap(), "powershell");
        assert_eq!(of(Some("a.bat"), "x").unwrap().unwrap(), "cmd");
        for (name, content) in [
            ("a.exe", "x"),
            ("a.sh", "\0"),
            ("a.sh", "#!/bin/sh\r\nx"),
            ("a.sh", &"x".repeat(MAX_SIZE + 1)),
        ] {
            assert!(of(Some(name), content).is_err(), "{name}");
        }
    }

    #[test]
    fn a_first_line_names_a_program() {
        let of = |line: &str| {
            let words = first_line(line.as_bytes());
            let words: Vec<_> = words.iter().map(|word| word.to_str().unwrap()).collect();
            words.join(" ")
        };
        assert_eq!(of("#!/bin/sh\nexit 1"), "sh");
        assert_eq!(of("#! /bin/bash -eu\n"), "bash -eu");
        assert_eq!(of("#!/usr/bin/env python3\n"), "python3");
        assert_eq!(of("#!/usr/bin/env -S node --test\nx"), "node --test");
        assert_eq!(of("#!powershell\r\n"), "powershell");
        assert_eq!(of("#!"), "");
    }

    #[test]
    fn line_ends_become_those_of_windows() {
        assert_eq!(with_carriage_returns(b"a\nb\r\n\nc"), b"a\r\nb\r\n\r\nc");
    }

    #[test]
    fn any_content_arrives_as_it_is() {
        for content in [&b"echo \xe6\xbc\xa2"[..], b"echo \xff\n", b""] {
            let content = Content::from(content.to_vec());
            let json = serde_json::to_string(&content).unwrap();
            assert_eq!(serde_json::from_str::<Content>(&json).unwrap(), content);
        }
    }
}
