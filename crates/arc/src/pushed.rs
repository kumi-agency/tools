use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ash::text::Text;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::{Error, ErrorCode};
use crate::names::name_of;
use crate::tree::{self, Entry, What};

const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
const MOST: usize = 100;
const RESTLESS: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Push {
    pub ssh: String,
    pub dir: String,
    pub to: String,
    pub whole: String,
    pub home: String,
    pub from: Text,
    pub top: Text,
    pub session: String,
    pub called_in: Text,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub state: String,
    pub time_ms: u64,
    #[serde(default)]
    pub is_compared: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restless: Vec<(Text, u32)>,
}

#[derive(Default, Serialize, Deserialize)]
struct Pushes {
    schema: u32,
    pushes: Vec<Push>,
}

#[derive(Debug, Clone)]
pub struct Here {
    pub dir: PathBuf,
    pub top: PathBuf,
    pub session: String,
    pub named: Option<PathBuf>,
}

impl Here {
    pub fn new(dir: &Path, session: String) -> Result<Self, Error> {
        let dir = files::canonical(dir).map_err(|_| {
            let message = "the current directory is gone";
            Error::new(ErrorCode::Directory, message)
        })?;
        let top = tree::workspace(&dir).unwrap_or(&dir).to_owned();
        Ok(Self {
            dir,
            top,
            session,
            named: None,
        })
    }

    fn is_in(&self, push: &Push) -> bool {
        let from = push.from.as_path();
        self.dir.starts_with(from) || self.named.as_deref() == Some(from)
    }

    fn has_called(&self, push: &Push) -> bool {
        push.session == self.session && push.called_in.as_path() == self.top
    }

    fn knows(&self, push: &Push) -> bool {
        self.is_in(push) || self.has_called(push) || push.top.as_path() == self.top
    }

    pub fn latest<'a>(&self, pushes: &'a [Push]) -> Vec<&'a Push> {
        let mut known: Vec<&Push> = pushes.iter().filter(|push| self.knows(push)).collect();
        let is_own = |push: &Push| self.is_in(push) || self.has_called(push);
        known.sort_by_key(|push| (&push.dir, Reverse((is_own(push), push.time_ms))));
        known.dedup_by_key(|push| &push.dir);
        known
    }

    pub fn command(&self, push: &Push, node: &str, name: Option<&str>) -> Vec<String> {
        let from = push.from.as_path();
        let named = name.filter(|name| *name != "@" && self.named.as_deref() == Some(from));
        let from = match (named, from.strip_prefix(&self.dir)) {
            (Some(name), _) => name.to_owned(),
            (None, Ok(rest)) if rest.as_os_str().is_empty() => ".".to_owned(),
            (None, Ok(rest)) => {
                let rest = rest.to_string_lossy().into_owned();
                match rest.starts_with(['@', '-']) {
                    true => format!("./{rest}"),
                    false => rest,
                }
            }
            (None, Err(_)) => from.to_string_lossy().into_owned(),
        };
        let is_known = name_of(&push.to).is_none_or(|(first, _)| Some(first) == name);
        let to = if is_known { &push.to } else { &push.dir };
        let options = |option: &str, patterns: &[String]| -> Vec<String> {
            let pairs = patterns.iter();
            let pairs = pairs.flat_map(|pattern| [option.to_owned(), pattern.clone()]);
            pairs.collect()
        };
        let mut words = vec!["push".to_owned(), from, format!("{node}:{to}")];
        words.extend(options("--include", &push.include));
        words.extend(options("--exclude", &push.exclude));
        words
    }
}

fn parts(path: &str, is_windows: bool) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split(|c| c == '/' || is_windows && c == '\\') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part if is_windows => parts.push(part.to_lowercase()),
            part => parts.push(part.to_owned()),
        }
    }
    parts
}

pub fn whole(given: &str, home: &str, base: &str, is_windows: bool) -> String {
    let is_separator = |c: char| c == '/' || is_windows && c == '\\';
    let is_absolute = given.starts_with(is_separator)
        || is_windows && given.get(1..).is_some_and(|rest| rest.starts_with(':'));
    match given.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(is_separator) => {
            format!("{home}{rest}")
        }
        _ if is_absolute => given.to_owned(),
        _ => format!("{base}/{given}"),
    }
}

pub fn around<'a>(
    pushes: &'a [Push],
    dir: &str,
    workdir: &str,
    is_windows: bool,
) -> Option<&'a str> {
    let distance = |push: &Push| {
        let base = whole(workdir, &push.home, &push.home, is_windows);
        let dir = parts(&whole(dir, &push.home, &base, is_windows), is_windows);
        let roots = [&push.whole, &push.dir].map(|root| parts(root, is_windows));
        let above = roots.iter().filter(|root| dir.starts_with(root));
        above.map(|root| dir.len() - root.len()).min()
    };
    let near = pushes
        .iter()
        .filter_map(|push| Some((distance(push)?, push)));
    near.min_by_key(|(distance, _)| *distance)
        .map(|(_, push)| &*push.dir)
}

fn folder() -> Result<PathBuf, Error> {
    let folder = files::state()?.join("pushed");
    files::private_folder(&folder)?;
    Ok(folder)
}

fn list_of(node: &str) -> Result<PathBuf, Error> {
    Ok(folder()?.join(format!("{node}.json")))
}

fn entries_of(node: &str, push: &Push) -> Result<PathBuf, Error> {
    let folder = folder()?.join("files");
    files::private_folder(&folder)?;
    let mut sum = blake3::Hasher::new();
    for part in [node.as_bytes(), push.dir.as_bytes()] {
        sum.update(part).update(&[0]);
    }
    sum.update(push.from.as_os_str().as_encoded_bytes());
    Ok(folder.join(format!("{}.json", &sum.finalize().to_hex()[..32])))
}

pub fn to(node: &str, ssh: &str) -> Vec<Push> {
    let list = list_of(node).and_then(|list| files::load_known::<Pushes>(&list));
    let mut pushes = list.ok().flatten().unwrap_or_default().pushes;
    pushes.retain(|push| push.ssh == ssh);
    pushes
}

pub fn entries(node: &str, push: &Push) -> Option<Vec<Entry>> {
    files::load(&entries_of(node, push).ok()?).ok().flatten()
}

fn update<T>(
    node: &str,
    change: impl FnOnce(&mut Vec<Push>) -> Result<T, Error>,
) -> Result<T, Error> {
    let _lock = files::lock(&folder()?.join("lock"), true)?;
    let list = list_of(node)?;
    let known = match files::load_known::<Pushes>(&list) {
        Err(error) if error.code == ErrorCode::State => return Err(error),
        known => known.ok().flatten().unwrap_or_default(),
    };
    let mut pushes = known.pushes.clone();
    let result = change(&mut pushes)?;
    if pushes != known.pushes {
        let schema = files::FORMAT;
        files::save(&list, &Pushes { schema, pushes })?;
    }
    Ok(result)
}

pub fn now() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_millis() as u64)
}

pub fn note(node: &str, mut push: Push, entries: &[Entry]) -> Result<(), Error> {
    update(node, |pushes| {
        files::save(&entries_of(node, &push)?, &entries)?;
        let is_it = |other: &Push| (&other.dir, &other.from) == (&push.dir, &push.from);
        if let Some(at) = pushes.iter().position(is_it) {
            push.restless = pushes.remove(at).restless;
        }
        let oldest = push.time_ms.saturating_sub(KEPT.as_millis() as u64);
        pushes.insert(0, push);
        let (kept, old) = std::mem::take(pushes)
            .into_iter()
            .enumerate()
            .partition::<Vec<_>, _>(|(index, push)| *index < MOST && push.time_ms >= oldest);
        for (_, push) in old {
            let _ = fs::remove_file(entries_of(node, &push)?);
        }
        pushes.extend(kept.into_iter().map(|(_, push)| push));
        Ok(())
    })
}

pub fn note_file(
    node: &str,
    dir: &str,
    file: &Text,
    from: &Path,
    what: &What,
) -> Result<(), Error> {
    update(node, |pushes| {
        for push in pushes.iter().filter(|push| push.dir == dir) {
            if push.from.as_path().join(file.as_path()) != from {
                continue;
            }
            let Some(mut entries) = entries(node, push) else {
                continue;
            };
            entries.retain(|entry| entry.path != *file);
            entries.push(Entry {
                path: file.clone(),
                what: what.clone(),
            });
            files::save(&entries_of(node, push)?, &entries)?;
        }
        Ok(())
    })
}

pub fn without_restless(
    node: &str,
    push: &Push,
    changed: &[Text],
) -> Result<Option<Vec<Text>>, Error> {
    update(node, |pushes| {
        let is_it = |other: &&mut Push| {
            (&other.dir, &other.from, other.time_ms) == (&push.dir, &push.from, push.time_ms)
        };
        let Some(push) = pushes.iter_mut().find(is_it) else {
            return Ok(None);
        };
        let times = |push: &Push, path: &Text| {
            let known = push.restless.iter().find(|(other, _)| other == path);
            known.map_or(0, |(_, times)| *times)
        };
        if !push.is_compared {
            let changed = changed.iter();
            push.restless = changed
                .map(|path| (path.clone(), times(push, path) + 1))
                .collect();
            push.is_compared = true;
        }
        let is_calm = |path: &&Text| times(push, path) < RESTLESS;
        Ok(Some(changed.iter().filter(is_calm).cloned().collect()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(to: &str, from: &str, time_ms: u64) -> Push {
        Push {
            ssh: "x".to_owned(),
            dir: format!("/real{to}"),
            to: to.to_owned(),
            whole: to.to_owned(),
            home: "/home/b".to_owned(),
            from: from.into(),
            top: from.into(),
            session: "s".to_owned(),
            called_in: from.into(),
            include: Vec::new(),
            exclude: Vec::new(),
            state: String::new(),
            time_ms,
            is_compared: false,
            restless: Vec::new(),
        }
    }

    fn here(dir: &str, top: &str) -> Here {
        Here {
            dir: dir.into(),
            top: top.into(),
            session: "s".to_owned(),
            named: None,
        }
    }

    #[test]
    fn a_directory_is_found_by_each_of_its_names() {
        let pushes = [
            push("/home/b/api", "/a", 1),
            push("/home/b/api/sub", "/b", 1),
            push("/home/b/w/x", "/c", 1),
        ];
        let at = |dir: &str| around(&pushes, dir, "~", false);
        for dir in [
            "api",
            "./api/",
            "~/api",
            "/home/b/api",
            "/real/home/b/api",
            "api/src",
            "w/../api",
        ] {
            assert_eq!(at(dir), Some("/real/home/b/api"), "{dir}");
        }
        assert_eq!(at("api/sub/x"), Some("/real/home/b/api/sub"));
        for dir in ["", "w", "api2", "/api", "~/", "..", "~b/api"] {
            assert_eq!(at(dir), None, "{dir}");
        }
        assert_eq!(around(&pushes, "x", "w", false), Some("/real/home/b/w/x"));
        let mut on_windows = push("c:/Users/b/api", "/a", 1);
        on_windows.home = r"C:\Users\b".to_owned();
        let pushes = [on_windows];
        for dir in ["api", r"API\src", r"C:\users\b\api", "~/api"] {
            assert!(around(&pushes, dir, "~", true).is_some(), "{dir}");
        }
    }

    #[test]
    fn only_a_workspace_that_has_pushed_knows_it() {
        let mut of_web = push("/w", "/web", 2);
        of_web.called_in = "/main".into();
        let pushes = [push("/w", "/main", 1), of_web, push("/w", "/other", 3)];
        let from = |here: &Here| -> Vec<String> {
            let latest = here.latest(&pushes).into_iter();
            latest.map(|push| push.from.shown().into_owned()).collect()
        };
        assert_eq!(from(&here("/main/src", "/main")), ["/web"]);
        let mut later = here("/main/src", "/main");
        later.session = "t".to_owned();
        assert_eq!(from(&later), ["/main"]);
        assert_eq!(from(&here("/web", "/web")), ["/web"]);
        assert_eq!(from(&here("/new", "/new")), [] as [&str; 0]);
        let pushes = &pushes[1..];
        let latest = |here: &Here| here.latest(pushes).len();
        assert_eq!(latest(&here("/main", "/main")), 1);
        let mut other = here("/main", "/main");
        other.session = "t".to_owned();
        assert_eq!(latest(&other), 0);
        other.named = Some("/web".into());
        assert_eq!(latest(&other), 1);
    }

    #[test]
    fn the_command_works_where_it_is_printed() {
        let command =
            |here: &Here, push: &Push, name: Option<&str>| here.command(push, "n", name).join(" ");
        let mut web = push("api", "/main/web", 1);
        web.exclude = vec!["*.md".to_owned()];
        let end = "n:api --exclude *.md";
        for (dir, from) in [
            ("/main/web", "."),
            ("/main", "web"),
            ("/main/web/src", "/main/web"),
        ] {
            let printed = command(&here(dir, "/main"), &web, None);
            assert_eq!(printed, format!("push {from} {end}"));
        }
        let mut named = here("/else", "/else");
        named.named = Some("/main/web".into());
        assert_eq!(
            command(&named, &web, Some("@web")),
            format!("push @web {end}")
        );
        let own = push("@web", "/main/web", 1);
        assert_eq!(command(&named, &own, Some("@web")), "push @web n:@web");
        assert_eq!(
            command(&here("/main/web", "/main"), &own, None),
            "push . n:/real@web"
        );
    }
}
