use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::deploy::{self, Platform, RELEASES};
use crate::files::{self, cannot_use};
use crate::model::{Error, ErrorCode, printable};

const ALL: &str = ".local/share/agent-tools";
const BIN: &str = ".local/bin";
const SKILLS: &str = ".claude/skills";
const SETTINGS: &str = ".claude/settings.json";
const SHIMS: &str = ".ard/shims";
const GUIDE: &str = "agent-tools";
const CURRENT: &str = "current";
const PREVIOUS: &str = "previous";
const PACKAGES: &str = "packages";
const MIXED: &str = "before";
const LEFT: &str = "left";
const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const OLD_SKILLS: [&str; 4] = ["ard", "aed", "ash", "arc"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Package {
    tool: String,
    version: String,
    sum: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Set {
    version: String,
    packages: Vec<Package>,
    text: String,
}

impl Set {
    fn read(text: &str, target: &str) -> Option<Self> {
        let is_plain = |word: &&str| {
            let is_allowed = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
            word.starts_with(|c: char| c.is_ascii_alphanumeric()) && word.chars().all(is_allowed)
        };
        let mut lines = text.lines();
        let version = lines.next()?.strip_prefix("tools ").filter(is_plain)?;
        let mut packages = Vec::new();
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            let [tool, version, of, sum] = words[..] else {
                return None;
            };
            if !words.iter().all(is_plain) {
                return None;
            }
            if of == target {
                packages.push(Package {
                    tool: tool.to_owned(),
                    version: version.to_owned(),
                    sum: sum.to_owned(),
                });
            }
        }
        Some(Self {
            version: version.to_owned(),
            packages,
            text: text.to_owned(),
        })
    }
}

pub struct Source {
    base: String,
    is_given: bool,
    version: Option<String>,
}

impl Source {
    pub fn new(from: Option<&str>, version: Option<String>) -> Result<Self, Error> {
        let base = match from {
            None => RELEASES.to_owned(),
            Some(address) if address.contains("://") => address.trim_end_matches('/').to_owned(),
            Some(path) => {
                let path = Path::new(path);
                let whole = files::canonical(path).map_err(|error| cannot_use(path, &error))?;
                let whole = whole.to_string_lossy().replace('%', "%25");
                format!("file://{}", whole.replace(' ', "%20").replace('#', "%23"))
            }
        };
        Ok(Self {
            base,
            is_given: from.is_some(),
            version,
        })
    }

    fn fetch(&self, path: &str, to: &Path) -> Result<(), Error> {
        let url = format!("{}/{path}", self.base);
        let fetched = deploy::fetch(&url, to, self.is_given);
        fetched.map_err(|problem| {
            let message = format!("nothing was changed: cannot download {url}: {problem}");
            Error::new(ErrorCode::Deploy, message)
        })
    }

    fn set(&self, folder: &Path, target: &str) -> Result<Set, Error> {
        let path = match &self.version {
            Some(version) => format!("download/tools-v{version}/{PACKAGES}"),
            None => format!("latest/download/{PACKAGES}"),
        };
        let file = folder.join(PACKAGES);
        self.fetch(&path, &file)?;
        let text = fs::read_to_string(&file).map_err(|error| cannot_use(&file, &error))?;
        let refused = |problem: String| {
            let message = format!("nothing was changed: {}/{path} {problem}", self.base);
            Err(Error::new(ErrorCode::Deploy, message))
        };
        match Set::read(&text, target) {
            Some(set) if set.packages.is_empty() => refused(format!("has no package for {target}")),
            Some(set) => Ok(set),
            None => refused("is no list of packages".to_owned()),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub version: String,
    pub before: Option<String>,
    pub tools: Vec<String>,
    pub notes: Vec<String>,
}

pub struct Place {
    all: PathBuf,
    bin: PathBuf,
    home: PathBuf,
}

impl Place {
    pub fn of_user() -> Result<Self, Error> {
        let home = files::home()?;
        let (all, bin) = (home.join(ALL), home.join(BIN));
        for folder in [&all, &bin] {
            fs::create_dir_all(folder).map_err(|error| cannot_use(folder, &error))?;
        }
        Ok(Self { all, bin, home })
    }

    pub fn program(&self, tool: &str) -> PathBuf {
        self.bin.join(tool)
    }

    pub fn install(&self, source: &Source) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let platform = Platform::own().ok_or_else(|| {
            let message = "there are no packages for the system or processor of this machine";
            Error::new(ErrorCode::Platform, message)
        })?;
        let target = platform.target();
        let new = self.all.join(format!(".new-{}", files::unique()));
        files::private_folder(&new)?;
        let result = self.fetch(source, target, &new);
        let _ = fs::remove_dir_all(&new);
        let set = result?;
        let names: Vec<&str> = set.packages.iter().map(|one| &*one.tool).collect();
        self.adopt(&names)?;
        self.go_to(&set.version)
    }

    pub fn back(&self) -> Result<Change, Error> {
        let _lock = self.lock()?;
        let previous = self.version(PREVIOUS);
        let previous = previous.filter(|version| self.all.join(version).is_dir());
        match previous {
            Some(version) => self.go_to(&version),
            None => Err(Error::new(
                ErrorCode::NotFound,
                "there is no earlier version here to go back to",
            )),
        }
    }

    fn lock(&self) -> Result<Option<File>, Error> {
        files::lock(&self.all.join("lock"), true)
    }

    fn version(&self, link: &str) -> Option<String> {
        let target = fs::read_link(self.all.join(link)).ok()?;
        target.to_str().map(str::to_owned)
    }

    fn fetch(&self, source: &Source, target: &str, new: &Path) -> Result<Set, Error> {
        let set = source.set(new, target)?;
        let folder = self.all.join(&set.version);
        let is_there = |package: &Package| folder.join(&package.tool).is_file();
        let is_same = fs::read_to_string(folder.join(PACKAGES)).is_ok_and(|it| it == set.text);
        if is_same && set.packages.iter().all(is_there) {
            return Ok(set);
        }
        thread::scope(|scope| {
            let all = set.packages.iter();
            let all = all.map(|package| scope.spawn(|| fetch(source, package, target, new)));
            let all: Vec<_> = all.collect();
            let mut all = all.into_iter();
            all.try_for_each(|one| one.join().expect("no panic"))
        })?;
        self.put(new, &folder)?;
        Ok(set)
    }

    fn put(&self, new: &Path, folder: &Path) -> Result<(), Error> {
        let old = self.all.join(format!(".old-{}", files::unique()));
        let has_old = fs::rename(folder, &old).is_ok();
        fs::rename(new, folder).map_err(|error| {
            if has_old {
                let _ = fs::rename(&old, folder);
            }
            cannot_use(folder, &error)
        })?;
        let _ = fs::remove_dir_all(&old);
        Ok(())
    }

    fn adopt(&self, names: &[&str]) -> Result<(), Error> {
        if self.version(CURRENT).is_some() {
            return Ok(());
        }
        let found = names.iter().filter(|name| self.program(name).is_file());
        let found: Vec<(&str, Option<String>)> = found
            .map(|name| (*name, version_of(name, &self.program(name))))
            .collect();
        let Some((_, first)) = found.first() else {
            return Ok(());
        };
        let is_one = found.iter().all(|(_, version)| version == first);
        let version = first.clone().filter(|_| is_one);
        let version = version.unwrap_or_else(|| MIXED.to_owned());
        let folder = self.all.join(&version);
        if !folder.exists() {
            let new = self.all.join(format!(".new-{}", files::unique()));
            files::private_folder(&new)?;
            for (name, _) in &found {
                let to = new.join(name);
                fs::copy(self.program(name), &to).map_err(|error| cannot_use(&to, &error))?;
            }
            self.put(&new, &folder)?;
        }
        self.point(CURRENT, &version)?;
        self.link_tools()
    }

    fn go_to(&self, version: &str) -> Result<Change, Error> {
        let before = self.version(CURRENT);
        let before = before.filter(|before| before != version);
        if let Some(before) = &before {
            let _ = File::create(self.all.join(before).join(LEFT));
            self.point(PREVIOUS, before)?;
        }
        self.point(CURRENT, version)?;
        self.link_tools()?;
        let mut change = Change {
            version: version.to_owned(),
            before,
            tools: self.tools(),
            notes: Vec::new(),
        };
        self.renew_guide(&mut change.notes);
        self.renew_shims(&mut change.notes);
        change.notes.extend(self.old_hook());
        change.notes.extend(self.other_on_path());
        self.delete_old();
        Ok(change)
    }

    fn point(&self, link: &str, version: &str) -> Result<(), Error> {
        put_link(Path::new(version), &self.all.join(link))
    }

    fn tools(&self) -> Vec<String> {
        let entries = fs::read_dir(self.all.join(CURRENT));
        let names = entries.into_iter().flatten().flatten();
        let names = names.filter_map(|entry| entry.file_name().into_string().ok());
        let mut names: Vec<String> = names
            .filter(|name| name != PACKAGES && name != LEFT)
            .collect();
        names.sort();
        names
    }

    fn link_tools(&self) -> Result<(), Error> {
        let current = self.all.join(CURRENT);
        for name in self.tools() {
            let (target, link) = (current.join(&name), self.program(&name));
            if fs::read_link(&link).ok().as_ref() != Some(&target) {
                put_link(&target, &link)?;
            }
        }
        for entry in fs::read_dir(&self.bin).into_iter().flatten().flatten() {
            let path = entry.path();
            let target = fs::read_link(&path);
            if target.is_ok_and(|target| target.starts_with(&current) && !target.exists()) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }

    fn renew_guide(&self, notes: &mut Vec<String>) {
        let skills = self.home.join(SKILLS);
        let file = skills.join(GUIDE).join("SKILL.md");
        let guide = said(Command::new(self.program("ard")).args(["skills", "guide"]));
        let written = guide.and_then(|text| {
            fs::create_dir_all(skills.join(GUIDE))?;
            files::replace(&file, text.as_bytes())
        });
        if let Err(error) = written {
            notes.push(format!("{} is not renewed: {error}", file.display()));
            return;
        }
        for name in OLD_SKILLS {
            let folder = skills.join(name);
            let names = fs::read_dir(&folder).into_iter().flatten().flatten();
            let names: Vec<_> = names.map(|entry| entry.file_name()).collect();
            let text = fs::read_to_string(folder.join("SKILL.md")).unwrap_or_default();
            if names == ["SKILL.md"] && is_about(&text, name) {
                let _ = fs::remove_dir_all(&folder);
            }
        }
    }

    fn renew_shims(&self, notes: &mut Vec<String>) {
        let shims = self.home.join(SHIMS);
        if shims.is_dir()
            && let Err(error) = said(Command::new(self.program("ard")).arg("shims").arg(&shims))
        {
            notes.push(format!("{} are not renewed: {error}", shims.display()));
        }
    }

    fn old_hook(&self) -> Option<String> {
        let text = fs::read_to_string(self.home.join(SETTINGS)).ok()?;
        text.contains("ash handover").then(|| {
            format!("~/{SETTINGS} has a hook that calls `ash handover`, which is gone; delete it")
        })
    }

    fn other_on_path(&self) -> Option<String> {
        let path = env::var_os("PATH")?;
        let is_own = |folder: &PathBuf| files::canonical(folder).ok() == canonical(&self.bin);
        let folders: Vec<PathBuf> = env::split_paths(&path).collect();
        if !folders.iter().any(is_own) {
            return Some(format!(
                "~/{BIN} is not in PATH; add this to the profile of your shell: export \
                 PATH=\"$HOME/{BIN}:$PATH\""
            ));
        }
        let earlier = folders.iter().take_while(|folder| !is_own(folder));
        let tools = self.tools();
        let hidden = earlier.flat_map(|folder| tools.iter().map(|name| folder.join(name)));
        let shims = self.home.join(SHIMS);
        let mut hidden = hidden.filter(|path| path.is_file() && !path.starts_with(&shims));
        hidden.next().map(|path| {
            format!(
                "{} comes first in PATH, so it still runs; delete it",
                path.display()
            )
        })
    }

    fn delete_old(&self) {
        let used = [CURRENT, PREVIOUS].map(|link| self.version(link));
        for entry in fs::read_dir(&self.all).into_iter().flatten().flatten() {
            let folder = entry.path();
            let name = entry.file_name().into_string().ok();
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let age = files::age(&folder.join(LEFT)).or_else(|| files::age(&folder));
            if is_folder && !used.contains(&name) && age.is_some_and(|age| age > KEPT) {
                let _ = fs::remove_dir_all(&folder);
            }
        }
    }
}

fn canonical(path: &Path) -> Option<PathBuf> {
    files::canonical(path).ok()
}

fn is_about(text: &str, name: &str) -> bool {
    let mut lines = text.lines().take(10);
    lines.any(|line| line == format!("name: {name}") || line == format!("# {name}"))
}

fn put_link(target: &Path, link: &Path) -> Result<(), Error> {
    let name = link.file_name().unwrap_or_default().to_string_lossy();
    let new = link.with_file_name(format!(".{name}.{}", files::unique()));
    let put = symlink(target, &new).and_then(|()| fs::rename(&new, link));
    put.map_err(|error| {
        let _ = fs::remove_file(&new);
        cannot_use(link, &error)
    })
}

fn fetch(source: &Source, package: &Package, target: &str, new: &Path) -> Result<(), Error> {
    let Package { tool, version, sum } = package;
    let name = format!("{tool}-{version}-{target}");
    let archive = new.join(format!("{name}.tar.gz"));
    source.fetch(
        &format!("download/{tool}-v{version}/{name}.tar.gz"),
        &archive,
    )?;
    let failed = |problem: &str| {
        let message = format!("nothing was changed: {name}.tar.gz {problem}");
        Error::new(ErrorCode::Deploy, message)
    };
    let found = deploy::sum_of(&archive).map_err(|error| cannot_use(&archive, &error))?;
    if found != *sum {
        return Err(failed("does not have the sum that the release names"));
    }
    let mut tar = Command::new("tar");
    tar.arg("-xzf")
        .arg(&archive)
        .arg(format!("{name}/{tool}"))
        .current_dir(new);
    said(&mut tar).map_err(|error| failed(&format!("cannot be unpacked: {error}")))?;
    let program = new.join(tool);
    let moved = fs::rename(new.join(&name).join(tool), &program)
        .and_then(|()| fs::remove_dir(new.join(&name)))
        .and_then(|()| fs::remove_file(&archive));
    moved.map_err(|error| cannot_use(&program, &error))?;
    match version_of(tool, &program).as_ref() == Some(version) {
        true => Ok(()),
        false => Err(failed("has a program that does not run here")),
    }
}

fn version_of(tool: &str, program: &Path) -> Option<String> {
    let text = said(Command::new(program).arg("--version")).ok()?;
    let version = text.trim().strip_prefix(tool)?.trim_start();
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
    let is_version = version.starts_with(|c: char| c.is_ascii_digit());
    (is_version && version.chars().all(is_allowed)).then(|| version.to_owned())
}

fn said(command: &mut Command) -> io::Result<String> {
    let program = command.get_program().to_owned();
    let output = command.stdin(Stdio::null()).output().map_err(|error| {
        let name = Path::new(&program).file_name().unwrap_or(OsStr::new(""));
        io::Error::new(
            error.kind(),
            format!("cannot start {}: {error}", name.display()),
        )
    })?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => {
            let said = String::from_utf8_lossy(&output.stderr);
            Err(io::Error::other(printable(said.trim())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_names_what_there_is_for_this_system() {
        let text = "tools 1.2.0\nard 1.1.0 x aa\naed 1.2.0 y bb\naui 0.3.0 x cc\n";
        let set = Set::read(text, "x").unwrap();
        let names: Vec<_> = set
            .packages
            .iter()
            .map(|one| (&*one.tool, &*one.version, &*one.sum))
            .collect();
        assert_eq!(set.version, "1.2.0");
        assert_eq!(names, [("ard", "1.1.0", "aa"), ("aui", "0.3.0", "cc")]);
        assert_eq!(Set::read(text, "z").unwrap().packages, []);
        for odd in [
            "",
            "tools ../x\n",
            "tools 1\nard 1 x\n",
            "tools 1\n../ard 1 x aa\n",
            "<html>\n",
        ] {
            assert_eq!(Set::read(odd, "x"), None, "{odd}");
        }
    }

    #[test]
    fn only_a_skill_about_the_tool_itself_is_old() {
        assert!(is_about(
            "---\nname: ard\ndescription: x\n---\n\n# ard\n",
            "ard"
        ));
        assert!(is_about("# ash\n\ntext\n", "ash"));
        assert!(!is_about("---\nname: my-ard\n---\n", "ard"));
    }
}
