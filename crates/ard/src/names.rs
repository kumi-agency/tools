use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::elsewhere::called_in;
use crate::files::real;
use crate::history::version::colon_after_revision;
use crate::model::{Error, ErrorCode};
use crate::private::{check_owner, create_folder};
use crate::reader::on_one_line;
use crate::session;

const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const RESERVED: &str = "all";

static USED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

type Dirs = BTreeMap<String, PathBuf>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bound {
    pub name: String,
    pub dir: PathBuf,
    pub in_ash: bool,
}

pub fn is_name(text: &str) -> bool {
    let is_first = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    text.starts_with(is_first)
        && text.chars().all(|c| is_first(c) || c == '_' || c == '-')
        && text.contains(|c: char| c.is_ascii_lowercase())
        && text != RESERVED
}

fn split(arg: &OsStr) -> Option<(&str, &OsStr)> {
    let bytes = arg.as_encoded_bytes().strip_prefix(b"@")?;
    let is_separator = |byte: &u8| *byte == b'/' || (cfg!(windows) && *byte == b'\\');
    let end = bytes.iter().position(is_separator).unwrap_or(bytes.len());
    let name = std::str::from_utf8(&bytes[..end]).ok()?;
    let rest = unsafe { OsStr::from_encoded_bytes_unchecked(&bytes[end..]) };
    is_name(name).then_some((name, rest))
}

pub fn alone(arg: &OsStr) -> Option<&str> {
    let (name, rest) = split(arg)?;
    rest.is_empty().then_some(name)
}

pub fn expand(arg: &OsStr) -> Result<OsString, Error> {
    let bytes = arg.as_encoded_bytes();
    let (revision, path) = match bytes.first() {
        Some(b'@') if split(arg).is_some() => ("".as_ref(), arg),
        _ if bytes.windows(2).any(|pair| pair == b":@") => {
            let Some(colon) = colon_after_revision(bytes) else {
                return Ok(arg.to_owned());
            };
            let (revision, path) = bytes.split_at(colon + 1);
            let part = |bytes| unsafe { OsStr::from_encoded_bytes_unchecked(bytes) };
            (part(revision), part(path))
        }
        _ => return Ok(arg.to_owned()),
    };
    let Some((name, rest)) = split(path) else {
        return Ok(arg.to_owned());
    };
    let Some(bound) = Names::of_session()?.find(name)? else {
        return Ok(arg.to_owned());
    };
    if revision.is_empty() && is_beside(name) {
        return Err(usage(format!(
            "'@{name}' is a name for '{}', and there is something called that here, too; write \
             './@{name}' for the latter",
            shown(&bound.dir)
        )));
    }
    use_name(&bound);
    let mut whole = revision.to_owned();
    whole.push(bound.dir);
    whole.push(rest);
    Ok(whole)
}

fn use_name(bound: &Bound) {
    let Some(dir) = bound.dir.to_str() else {
        return;
    };
    let one = (dir.to_owned(), format!("@{}", bound.name));
    let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    if !used.contains(&one) {
        used.push(one);
        used.sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));
    }
}

pub fn use_all() {
    let names = Names::of_session();
    let names = names.and_then(|names| all_of(&names));
    names.iter().flatten().for_each(use_name);
}

pub fn named(path: &str) -> Cow<'_, str> {
    if let Cow::Owned(named) = without_revision(path) {
        return Cow::Owned(named);
    }
    if let Some(colon) = colon_after_revision(path.as_bytes())
        && let Cow::Owned(named) = without_revision(&path[colon + 1..])
    {
        return Cow::Owned(format!("{}:{named}", &path[..colon]));
    }
    Cow::Borrowed(path)
}

fn without_revision(path: &str) -> Cow<'_, str> {
    let used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    let slashed_path = slashed(path);
    let found = used.iter().find_map(|(dir, name)| {
        let rest = slashed_path.strip_prefix(&*slashed(dir))?;
        let is_below = rest.is_empty() || rest.starts_with(['/', ':']);
        is_below.then(|| format!("{name}{rest}"))
    });
    found.map_or(Cow::Borrowed(path), Cow::Owned)
}

fn slashed(path: &str) -> Cow<'_, str> {
    match cfg!(windows) {
        true => Cow::Owned(path.replace('\\', "/")),
        false => Cow::Borrowed(path),
    }
}

pub fn named_arg(arg: &OsStr) -> Cow<'_, OsStr> {
    match arg.to_str().map(named) {
        Some(Cow::Owned(text)) => Cow::Owned(text.into()),
        _ => Cow::Borrowed(arg),
    }
}

pub fn in_message(message: &str) -> String {
    let used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut message = message.to_owned();
    for (dir, name) in used.iter() {
        let with_slashes = slashed(dir);
        for dir in [&**dir, &*with_slashes] {
            for separator in ['/', '\\', '\'', ':'] {
                let to = if separator == '\\' { '/' } else { separator };
                message = message.replace(&format!("{dir}{separator}"), &format!("{name}{to}"));
            }
        }
    }
    message
}

pub fn expand_path(arg: &OsStr) -> Result<OsString, Error> {
    let whole = expand(arg)?;
    match split(&whole) {
        Some((name, _)) if !is_beside(name) => Err(Names::of_session()?.unknown(name)),
        _ => Ok(whole),
    }
}

pub fn is_beside(name: &str) -> bool {
    Path::new(&format!("@{name}")).symlink_metadata().is_ok()
}

pub fn directory(name: &str) -> Result<PathBuf, Error> {
    let names = Names::of_session()?;
    let found = names.find(name)?.ok_or_else(|| names.unknown(name))?;
    Ok(found.dir)
}

pub fn bind(name: &str, dir: &Path, force: bool) -> Result<Bound, Error> {
    let name = checked(name)?;
    let whole = whole_path(dir).map_err(|error| {
        let dir = dir.display();
        failure(format!("cannot give '{dir}' a name: {error}"))
    })?;
    let text = whole.to_str().filter(|text| !text.contains('\n'));
    let Some(text) = text else {
        return Err(failure(format!(
            "cannot give '{}' a name: its path is no plain text",
            whole.display()
        )));
    };
    let names = Names::of_session()?;
    let others = [names.own.get(name), names.ash.dirs().get(name)];
    if !force && let Some(other) = others.into_iter().flatten().find(|dir| **dir != whole) {
        return Err(usage(format!(
            "'{name}' is already the name of '{}'; take another one, or add --force to give it \
             to '{text}'",
            shown(other)
        )));
    }
    let in_ash = match &names.ash {
        Ash::Missing => false,
        Ash::Has(dirs) if dirs.get(name) == Some(&whole) => true,
        Ash::Has(_) => {
            let force = force.then_some("--force");
            let args = ["bind"].into_iter().chain(force).chain([name, text]);
            call_ash(&args.collect::<Vec<_>>())?;
            true
        }
    };
    let session = &names.session;
    match in_ash {
        true if names.own.contains_key(name) => session.update(|dirs| drop(dirs.remove(name)))?,
        true => {}
        false => session.update(|dirs| drop(dirs.insert(name.to_owned(), whole.clone())))?,
    }
    Ok(Bound {
        name: name.to_owned(),
        dir: whole,
        in_ash,
    })
}

pub fn unbind(name: &str) -> Result<Bound, Error> {
    let name = checked(name)?;
    let names = Names::of_session()?;
    let own = names.own.get(name);
    let in_ash = names.ash.dirs().get(name);
    let Some(dir) = in_ash.or(own).cloned() else {
        return Err(names.unknown(name));
    };
    if in_ash.is_some() {
        call_ash(&["unbind", name])?;
    }
    if own.is_some() {
        names.session.update(|dirs| drop(dirs.remove(name)))?;
    }
    Ok(Bound {
        name: name.to_owned(),
        dir,
        in_ash: in_ash.is_some(),
    })
}

pub fn all() -> Result<Vec<Bound>, Error> {
    all_of(&Names::of_session()?)
}

fn all_of(names: &Names) -> Result<Vec<Bound>, Error> {
    let mut all: Vec<Bound> = Vec::new();
    for (dirs, in_ash) in [(names.ash.dirs(), true), (&names.own, false)] {
        for (name, dir) in dirs {
            if !all.iter().any(|one| one.name == *name && one.dir == *dir) {
                all.push(Bound {
                    name: name.clone(),
                    dir: dir.clone(),
                    in_ash,
                });
            }
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

fn checked(name: &str) -> Result<&str, Error> {
    let name = name.strip_prefix('@').unwrap_or(name);
    if is_name(name) {
        return Ok(name);
    }
    Err(usage(match name {
        RESERVED => format!("'{name}' stands for all directories in ash; take another name"),
        _ => format!(
            "'{}' cannot be a name; it takes lowercase letters, digits, '-' and '_', and at \
             least one letter",
            on_one_line(name)
        ),
    }))
}

struct Names {
    session: Session,
    own: Dirs,
    ash: Ash,
}

impl Names {
    fn of_session() -> Result<Self, Error> {
        let session = Session::of_caller()?;
        Ok(Self {
            own: session.dirs()?,
            ash: Ash::ask(),
            session,
        })
    }

    fn find(&self, name: &str) -> Result<Option<Bound>, Error> {
        let bound = |dir: &PathBuf, in_ash| Bound {
            name: name.to_owned(),
            dir: dir.clone(),
            in_ash,
        };
        let found = match (self.own.get(name), self.ash.dirs().get(name)) {
            (Some(own), Some(other)) if own != other => {
                return Err(usage(format!(
                    "'{name}' is the name of '{}' in ard and of '{}' in ash; to decide, run \
                     'ard bind --force {name} DIR'",
                    shown(own),
                    shown(other)
                )));
            }
            (_, Some(dir)) => bound(dir, true),
            (Some(dir), None) => {
                self.session.touch();
                bound(dir, false)
            }
            (None, None) => return Ok(None),
        };
        if !found.dir.is_dir() {
            return Err(failure(format!(
                "'{name}' is the name of '{}', which is gone",
                shown(&found.dir)
            )));
        }
        Ok(Some(found))
    }

    fn unknown(&self, name: &str) -> Error {
        let names = self.own.keys().chain(self.ash.dirs().keys());
        let names: BTreeSet<&str> = names.map(String::as_str).collect();
        let names: Vec<&str> = names.into_iter().collect();
        let known = match names.is_empty() {
            true => String::new(),
            false => format!("; there is {}", names.join(", ")),
        };
        failure(format!(
            "no directory has the name '{name}'{known}; to give it to one, run 'ard bind {name} \
             DIR'"
        ))
    }
}

enum Ash {
    Missing,
    Has(Dirs),
}

impl Ash {
    fn dirs(&self) -> &Dirs {
        static NONE: Dirs = BTreeMap::new();
        match self {
            Self::Missing => &NONE,
            Self::Has(dirs) => dirs,
        }
    }

    fn ask() -> Self {
        #[derive(Deserialize)]
        struct Answer {
            data: Data,
        }
        #[derive(Deserialize)]
        struct Data {
            slots: Vec<Slot>,
        }
        #[derive(Deserialize)]
        struct Slot {
            name: String,
            dir: PathBuf,
        }
        let version = run_ash(&["--version"]).unwrap_or_default();
        let version = version.strip_prefix("ash ");
        if !version.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit())) {
            return Self::Missing;
        }
        let answer = run_ash(&["status", "--json"]).unwrap_or_default();
        let Ok(answer) = serde_json::from_str::<Answer>(&answer) else {
            return Self::Missing;
        };
        let slots = answer.data.slots.into_iter();
        Self::Has(slots.map(|slot| (slot.name, slot.dir)).collect())
    }
}

fn ash(args: &[&str]) -> Command {
    let mut command = Command::new("ash");
    command.args(args).current_dir(called_in());
    command.stdin(Stdio::null());
    command
}

fn run_ash(args: &[&str]) -> Option<String> {
    let output = ash(args).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then_some(text)
}

fn call_ash(args: &[&str]) -> Result<(), Error> {
    let output = ash(args).output();
    let output = output.map_err(|error| failure(format!("cannot run 'ash': {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr);
    let message = message.trim().trim_start_matches("[ash] ");
    Err(failure(format!("ash: {message}")))
}

struct Session {
    folder: PathBuf,
    id: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    names: Dirs,
}

impl Session {
    fn of_caller() -> Result<Self, Error> {
        Ok(Self {
            folder: folder(),
            id: session::Session::of_caller(None)?.id,
        })
    }

    fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.json", self.id))
    }

    fn failed(&self, error: &io::Error) -> Error {
        let folder = self.folder.display();
        failure(format!("cannot use '{folder}', where names are: {error}"))
    }

    fn dirs(&self) -> Result<Dirs, Error> {
        let bytes = match fs::read(self.file()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Dirs::new()),
            Err(error) => return Err(self.failed(&error)),
        };
        check_owner(&self.folder).map_err(|error| self.failed(&error))?;
        let stored: Result<Stored, _> = serde_json::from_slice(&bytes);
        let stored = stored.map_err(|error| self.failed(&error.into()))?;
        Ok(stored.names)
    }

    fn update(&self, change: impl FnOnce(&mut Dirs)) -> Result<(), Error> {
        let update = || -> io::Result<()> {
            create_folder(&self.folder)?;
            let lock = File::create(self.folder.join("lock"))?;
            lock.lock()?;
            self.forget_old();
            let mut names = self.dirs().map_err(io::Error::other)?;
            change(&mut names);
            let new = self.folder.join("new");
            fs::write(&new, serde_json::to_vec_pretty(&Stored { names })?)?;
            fs::rename(&new, self.file())
        };
        update().map_err(|error| self.failed(&error))
    }

    fn touch(&self) {
        let file = File::options().append(true).open(self.file());
        let _ = file.and_then(|file| file.set_modified(SystemTime::now()));
    }

    fn forget_old(&self) {
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let modified = entry.metadata().and_then(|metadata| metadata.modified());
            let age = modified.ok().and_then(|time| time.elapsed().ok());
            let is_names = entry.path().extension() == Some(OsStr::new("json"));
            if is_names && age.is_some_and(|age| age > KEPT) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn whole_path(dir: &Path) -> io::Result<PathBuf> {
    let whole = real(dir)?;
    if !whole.is_dir() {
        return Err(io::Error::other("it is not a directory"));
    }
    Ok(whole)
}

#[cfg(unix)]
fn folder() -> PathBuf {
    let user = unsafe { libc::geteuid() };
    env::temp_dir().join(format!("ard-{user}"))
}

#[cfg(not(unix))]
fn folder() -> PathBuf {
    env::temp_dir().join("ard")
}

fn shown(dir: &Path) -> String {
    on_one_line(&dir.to_string_lossy())
}

fn usage(message: String) -> Error {
    Error::new(ErrorCode::Usage, message)
}

fn failure(message: String) -> Error {
    Error::new(ErrorCode::Io, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_told_from_revisions_and_packages() {
        for (arg, expected) in [
            ("@web", Some(("web", ""))),
            ("@web/src/a.rs:10-40", Some(("web", "/src/a.rs:10-40"))),
            ("@api-2/", Some(("api-2", "/"))),
            ("@", None),
            ("@-", None),
            ("@--", None),
            ("@~2", None),
            ("@^", None),
            ("@{u}", None),
            ("@{upstream}:a.rs", None),
            ("@:a.rs", None),
            ("@12", None),
            ("@Web", None),
            ("@all", None),
            ("@web:a.rs", None),
            ("web", None),
            ("a@web", None),
        ] {
            let found = split(OsStr::new(arg));
            let expected = expected.map(|(name, rest)| (name, OsStr::new(rest)));
            assert_eq!(found, expected, "{arg}");
        }
    }

    #[test]
    fn a_path_in_a_directory_with_a_name_is_told_by_the_name() {
        let dir = if cfg!(windows) { r"D:\x\lib" } else { "/x/lib" };
        use_name(&Bound {
            name: "lib".into(),
            dir: dir.into(),
            in_ash: false,
        });
        let slashes = slashed(dir).into_owned();
        for dir in [dir, &slashes] {
            assert_eq!(named(dir), "@lib");
            assert_eq!(named(&format!("{dir}/src/a.py:3")), "@lib/src/a.py:3");
            assert_eq!(named(&format!("HEAD~1:{dir}/a.py")), "HEAD~1:@lib/a.py");
            assert_eq!(named(&format!("{dir}rary/a.py")), format!("{dir}rary/a.py"));
            assert_eq!(in_message(&format!("no '{dir}/a.py'")), "no '@lib/a.py'");
        }
        if cfg!(windows) {
            assert_eq!(named(r"D:/x/lib\src\a.py"), "@lib/src/a.py");
        }
    }
}
