use std::collections::HashMap;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime};

use ash::text::Text;
use ignore::WalkBuilder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::printable;
use crate::model::{Error, ErrorCode, printable_name};

pub const BUILT: [&str; 12] = [
    "target",
    "node_modules",
    ".venv",
    "__pycache__",
    ".gradle",
    ".next",
    ".nuxt",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".DS_Store",
];
const HISTORY: [&str; 2] = [".git", ".jj"];
const RACY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: Text,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    File {
        size: u64,
        is_executable: bool,
        sum: String,
    },
    Link {
        target: Text,
    },
}

impl What {
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File { sum, .. }, Self::File { sum: other, .. }) => sum == other,
            (Self::Link { target }, Self::Link { target: other }) => target == other,
            _ => false,
        }
    }

    pub fn size(&self) -> u64 {
        match self {
            Self::File { size, .. } => *size,
            Self::Link { .. } => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    size: u64,
    modified: i64,
    modified_nanos: i64,
    changed: i64,
    changed_nanos: i64,
    number: u64,
}

impl Stamp {
    #[cfg(unix)]
    pub fn of(_path: &Path, metadata: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;

        Self {
            size: metadata.size(),
            modified: metadata.mtime(),
            modified_nanos: metadata.mtime_nsec(),
            changed: metadata.ctime(),
            changed_nanos: metadata.ctime_nsec(),
            number: metadata.ino(),
        }
    }

    #[cfg(windows)]
    pub fn of(path: &Path, metadata: &Metadata) -> Self {
        use crate::windows::since_1970;
        use std::os::windows::fs::MetadataExt;

        let (changed, number) = crate::windows::change_of(path).unwrap_or_default();
        let (modified, modified_nanos) = since_1970(metadata.last_write_time());
        let (changed, changed_nanos) = since_1970(changed);
        Self {
            size: metadata.len(),
            modified,
            modified_nanos,
            changed,
            changed_nanos,
            number,
        }
    }

    fn is_recent(&self) -> bool {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs()) as i64;
        now - self.changed.max(self.modified) <= RACY.as_secs() as i64
    }
}

pub fn sum_of(path: &Path) -> io::Result<String> {
    let mut sum = blake3::Hasher::new();
    sum.update_reader(File::open(path)?)?;
    Ok(sum.finalize().to_hex().to_string())
}

#[cfg(unix)]
pub fn is_executable(metadata: &Metadata) -> bool {
    std::os::unix::fs::MetadataExt::mode(metadata) & 0o100 != 0
}

#[cfg(windows)]
pub fn is_executable(_metadata: &Metadata) -> bool {
    false
}

fn runs_elsewhere(path: &Path) -> bool {
    const STARTS: [&[u8]; 3] = [b"#!", b"\x7fELF", b"\xcf\xfa\xed\xfe"];

    let mut start = Vec::new();
    let read = File::open(path).and_then(|file| file.take(4).read_to_end(&mut start));
    read.is_ok() && STARTS.iter().any(|one| start.starts_with(one))
}

#[cfg(unix)]
pub fn portable(path: &Path) -> Text {
    path.as_os_str().into()
}
#[cfg(windows)]
pub use crate::windows::portable;

pub fn is_inside(path: &Path) -> bool {
    let is_plain = |part: Component| matches!(part, Component::Normal(_));
    !path.as_os_str().is_empty()
        && path.components().all(is_plain)
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && !path.as_os_str().as_encoded_bytes().ends_with(b"/")
}

pub fn leads_inside(path: &Path, target: &Path) -> bool {
    let mut depth = path.components().count().saturating_sub(1);
    for part in target.components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    !target.as_os_str().is_empty()
}

#[cfg(any(windows, test))]
pub fn follow(entries: &[Entry], path: &Path, target: &Path) -> PathBuf {
    const MOST: usize = 40;

    let links: HashMap<&Path, &Path> = entries
        .iter()
        .filter_map(|entry| match &entry.what {
            What::Link { target } => Some((entry.path.as_path(), target.as_path())),
            What::File { .. } => None,
        })
        .collect();
    let mut at = path.parent().unwrap_or(Path::new("")).to_owned();
    let mut left: Vec<Component> = target.components().rev().collect();
    let mut count = 0;
    while let Some(part) = left.pop() {
        match part {
            Component::ParentDir => drop(at.pop()),
            Component::Normal(name) => {
                at.push(name);
                if count < MOST
                    && let Some(next) = links.get(&*at)
                {
                    count += 1;
                    at.pop();
                    left.extend(next.components().rev());
                }
            }
            _ => {}
        }
    }
    at
}

pub fn shown(path: &Path) -> String {
    printable_name(&path.to_string_lossy())
}

pub fn some<'a>(paths: impl ExactSizeIterator<Item = &'a Path>) -> String {
    const MAX: usize = 20;
    let count = paths.len();
    let lines = paths.take(MAX).map(|path| format!("\n  {}", shown(path)));
    let mut lines: String = lines.collect();
    if count > MAX {
        lines += &format!("\n  and {} more", count - MAX);
    }
    lines
}

pub struct Choice {
    include: Option<Gitignore>,
    exclude: Option<Gitignore>,
}

impl Choice {
    pub fn new(root: &Path, include: &[String], exclude: &[String]) -> Result<Self, Error> {
        let build = |patterns: &[String]| -> Result<Option<Gitignore>, Error> {
            if patterns.is_empty() {
                return Ok(None);
            }
            let mut builder = GitignoreBuilder::new(root);
            for pattern in patterns {
                let added = builder.add_line(None, pattern);
                added.map_err(|error| {
                    Error::usage(format!("'{pattern}' is no pattern for files: {error}"))
                })?;
            }
            let built = builder.build();
            Ok(Some(
                built.map_err(|error| Error::usage(error.to_string()))?,
            ))
        };
        Ok(Self {
            include: build(include)?,
            exclude: build(exclude)?,
        })
    }

    fn leave_out(&self, found: &mut BTreeSet<PathBuf>) {
        found.retain(|path| {
            !path.components().any(|part| is_history(part.as_os_str()))
                && !Self::matches(self.exclude.as_ref(), path)
        });
    }

    fn matches(patterns: Option<&Gitignore>, path: &Path) -> bool {
        patterns.is_some_and(|patterns| {
            patterns
                .matched_path_or_any_parents(path, false)
                .is_ignore()
        })
    }
}

pub fn list(root: &Path, choice: &Choice) -> Result<(Vec<PathBuf>, Vec<String>), Error> {
    let mut notes = Vec::new();
    let mut found: BTreeSet<PathBuf> = BTreeSet::new();
    match workspace(root) {
        Some(top) if top.join(".git").exists() => {
            list_repository(root, Path::new(""), &mut found, &mut notes)?;
        }
        top => list_walked(root, top, &mut found)?,
    }
    if choice.include.is_some() {
        let walk = WalkBuilder::new(root)
            .standard_filters(false)
            .filter_entry(|entry| !is_history(entry.file_name()))
            .build();
        for entry in walk {
            let entry = entry.map_err(|error| Error::io(error.to_string()))?;
            let path = entry.path().strip_prefix(root).unwrap_or(entry.path());
            let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
            if !is_dir && Choice::matches(choice.include.as_ref(), path) {
                found.insert(path.to_owned());
            }
        }
    }
    choice.leave_out(&mut found);
    Ok((found.into_iter().collect(), notes))
}

pub fn list_without_git(root: &Path, choice: &Choice) -> Result<BTreeSet<PathBuf>, Error> {
    let mut found = BTreeSet::new();
    list_walked(root, workspace(root), &mut found)?;
    choice.leave_out(&mut found);
    Ok(found)
}

fn is_history(name: &OsStr) -> bool {
    HISTORY.iter().any(|history| name == *history)
}

pub fn workspace(dir: &Path) -> Option<&Path> {
    let is_top = |dir: &&Path| HISTORY.iter().any(|name| dir.join(name).exists());
    dir.ancestors().find(is_top)
}

fn list_repository(
    root: &Path,
    below: &Path,
    found: &mut BTreeSet<PathBuf>,
    notes: &mut Vec<String>,
) -> Result<(), Error> {
    let dir = root.join(below);
    let mut git = Command::new("git");
    git.arg("-C").arg(&dir);
    git.args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]);
    git.env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
        git.env_remove(name);
    }
    let output = git.output().map_err(|error| {
        let message = format!("arc needs git to tell which files of a repository to push: {error}");
        Error::io(message)
    })?;
    if !output.status.success() {
        let said = printable(String::from_utf8_lossy(&output.stderr).trim());
        return Err(Error::io(format!(
            "git cannot list {}: {said}",
            dir.display()
        )));
    }
    let names = output.stdout.split(|byte| *byte == 0);
    for name in names.filter(|name| !name.is_empty()) {
        let is_folder = name.ends_with(b"/");
        let name = name.strip_suffix(b"/").unwrap_or(name);
        let path = below.join(path_from_git(name)?);
        let metadata = root.join(&path).symlink_metadata();
        match metadata {
            Err(_) => {}
            Ok(metadata) if !metadata.is_dir() => drop(found.insert(path)),
            Ok(_) if root.join(&path).join(".git").exists() => {
                list_repository(root, &path, found, notes)?;
            }
            Ok(_) if is_folder => {}
            Ok(_) => notes.push(format!(
                "the submodule {} is not checked out, so it is missing there too; to get it: git \
                 submodule update --init --recursive",
                shown(&path)
            )),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn path_from_git(name: &[u8]) -> Result<PathBuf, Error> {
    let name: &OsStr = std::os::unix::ffi::OsStrExt::from_bytes(name);
    Ok(name.into())
}

#[cfg(windows)]
fn path_from_git(name: &[u8]) -> Result<PathBuf, Error> {
    let text = std::str::from_utf8(name).map_err(|_| {
        let name = printable(&String::from_utf8_lossy(name));
        Error::new(ErrorCode::Path, format!("the name '{name}' is no text"))
    })?;
    Ok(text.split('/').collect())
}

fn list_walked(
    root: &Path,
    top: Option<&Path>,
    found: &mut BTreeSet<PathBuf>,
) -> Result<(), Error> {
    let is_built = |name: &OsStr| BUILT.iter().any(|built| name == *built);
    let is_plain = top.is_none();
    let mut walk = WalkBuilder::new(root);
    walk.standard_filters(false).git_ignore(true);
    match top {
        Some(top) => walk
            .parents(true)
            .git_exclude(true)
            .git_global(true)
            .current_dir(top),
        None => walk.require_git(false),
    };
    walk.filter_entry(move |entry| {
        let name = entry.file_name();
        entry.depth() == 0 || !is_history(name) && !(is_plain && is_built(name))
    });
    let walk = walk.build();
    for entry in walk {
        let entry = entry.map_err(|error| Error::io(error.to_string()))?;
        if !entry.file_type().is_some_and(|kind| kind.is_dir()) {
            let path = entry.path().strip_prefix(root).unwrap_or(entry.path());
            found.insert(path.to_owned());
        }
    }
    Ok(())
}

pub fn list_all(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let dir = root.join(&folder);
        let is_root = folder.as_os_str().is_empty();
        let failed = |error: io::Error| files::cannot_use(&dir, &error);
        let entries = match fs::read_dir(&dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound && !is_root => continue,
            entries => entries.map_err(failed)?,
        };
        for entry in entries {
            let entry = entry.map_err(failed)?;
            let path = folder.join(entry.file_name());
            match entry.file_type().map_err(failed)?.is_dir() {
                true => folders.push(path),
                false => found.push(path),
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

#[derive(Default, Serialize, Deserialize)]
struct Sums(Vec<(Text, Stamp, String)>);

pub fn scan(
    root: &Path,
    paths: Vec<PathBuf>,
    cache: Option<&Path>,
) -> Result<(Vec<Entry>, Vec<String>), Error> {
    let known: Sums = cache
        .and_then(|cache| files::load(cache).ok().flatten())
        .unwrap_or_default();
    let known: HashMap<OsString, (Stamp, String)> = known
        .0
        .into_iter()
        .map(|(path, stamp, sum)| (path.0, (stamp, sum)))
        .collect();
    let threads = thread::available_parallelism().map_or(4, |count| count.get().min(8));
    let size = paths.len().div_ceil(threads).max(1);
    let scanned: Vec<Result<Vec<_>, Error>> = thread::scope(|scope| {
        let look = |paths: &[PathBuf]| {
            let looked = paths.iter().map(|path| look(root, path, &known));
            looked.collect::<Result<Vec<_>, _>>()
        };
        let threads: Vec<_> = paths
            .chunks(size)
            .map(|paths| scope.spawn(move || look(paths)))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join());
        results.map(|result| result.expect("no panic")).collect()
    });
    let (mut entries, mut notes, mut sums) = (Vec::new(), Vec::new(), Vec::new());
    let mut is_news = false;
    for looked in scanned.into_iter().collect::<Result<Vec<_>, _>>()? {
        for one in looked {
            match one {
                Looked::Entry(entry, stamp) => {
                    if let What::File { sum, .. } = &entry.what
                        && !stamp.is_recent()
                    {
                        let before = known.get(entry.path.as_os_str());
                        is_news |= before.is_none_or(|(before, _)| *before != stamp);
                        sums.push((entry.path.clone(), stamp, sum.clone()));
                    }
                    entries.push(entry);
                }
                Looked::Odd(note) => notes.push(note),
                Looked::Gone => {}
            }
        }
    }
    if let Some(cache) = cache
        && (is_news || sums.len() != known.len())
    {
        let _ = files::save(cache, &Sums(sums));
    }
    Ok((entries, notes))
}

enum Looked {
    Entry(Entry, Stamp),
    Odd(String),
    Gone,
}

fn look(
    root: &Path,
    path: &Path,
    known: &HashMap<OsString, (Stamp, String)>,
) -> Result<Looked, Error> {
    let whole = root.join(path);
    let failed = |error: io::Error| files::cannot_use(&whole, &error);
    let metadata = match whole.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Looked::Gone),
        Err(error) => return Err(failed(error)),
    };
    let stamp = Stamp::of(&whole, &metadata);
    let what = if metadata.is_symlink() {
        What::Link {
            target: portable(&fs::read_link(&whole).map_err(failed)?),
        }
    } else if metadata.is_file() {
        let known = known.get(portable(path).as_os_str());
        let known = known.filter(|(known, _)| *known == stamp);
        What::File {
            size: metadata.len(),
            is_executable: is_executable(&metadata) || cfg!(windows) && runs_elsewhere(&whole),
            sum: match known {
                Some((_, sum)) => sum.clone(),
                None => sum_of(&whole).map_err(failed)?,
            },
        }
    } else {
        let note = format!(
            "left out {}, which is neither a file nor a link",
            shown(path)
        );
        return Ok(Looked::Odd(note));
    };
    let path = portable(path);
    Ok(Looked::Entry(Entry { path, what }, stamp))
}

pub fn are_there(root: &Path, paths: &[Text]) -> Vec<bool> {
    let mut folders: HashMap<PathBuf, HashSet<OsString>> = HashMap::new();
    let mut has = |folder: &Path, name: &OsStr| {
        let names = folders.entry(folder.to_owned()).or_insert_with(|| {
            let entries = fs::read_dir(root.join(folder))
                .into_iter()
                .flatten()
                .flatten();
            entries.map(|entry| entry.file_name()).collect()
        });
        names.contains(name)
    };
    let mut is_there = |path: &Path| {
        if !is_inside(path) {
            return false;
        }
        let mut folder = PathBuf::new();
        for part in path.components() {
            if !has(&folder, part.as_os_str()) {
                return false;
            }
            folder.push(part);
        }
        let metadata = root.join(path).symlink_metadata();
        metadata.is_ok_and(|metadata| !metadata.is_dir())
    };
    paths.iter().map(|path| is_there(path.as_path())).collect()
}

pub fn check_links(entries: &[Entry]) -> Result<(), Error> {
    let leads_out = |entry: &&Entry| match &entry.what {
        What::Link { target } => !leads_inside(entry.path.as_path(), target.as_path()),
        What::File { .. } => false,
    };
    let odd: Vec<&Path> = entries
        .iter()
        .filter(leads_out)
        .map(|entry| entry.path.as_path())
        .collect();
    if odd.is_empty() {
        return Ok(());
    }
    let message = format!(
        "these symbolic links lead out of the directory:{}\nto leave them out: --exclude PATTERN",
        some(odd.into_iter())
    );
    Err(Error::new(ErrorCode::Path, message))
}

pub fn folded(path: &Path) -> OsString {
    match path.to_str() {
        Some(path) => path.to_lowercase().into(),
        None => path.as_os_str().to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_elsewhere_stays_inside() {
        for path in ["a", "a/b", "...", "a b/\u{e9}"] {
            assert!(is_inside(Path::new(path)), "{path}");
        }
        for path in ["", "/a", "../a", "a/../b", "a/", ".", "./a", "a\0"] {
            assert!(!is_inside(Path::new(path)), "{path:?}");
        }
    }

    #[test]
    fn a_link_stays_inside() {
        let inside = |path: &str, target: &str| leads_inside(Path::new(path), Path::new(target));
        assert!(inside("a", "b"));
        assert!(inside("a/b", "../c"));
        assert!(inside("a/b/c", "../../d/../e"));
        assert!(inside("a", "./b/.."));
        assert!(!inside("a", "../b"));
        assert!(!inside("a/b", "../../c"));
        assert!(!inside("a", "b/../../c/d"));
        assert!(!inside("a", "/etc/passwd"));
        assert!(!inside("a", ""));
    }

    #[test]
    fn links_are_followed_to_their_end() {
        let link = |path: &str, target: &str| Entry {
            path: path.to_owned().into(),
            what: What::Link {
                target: target.to_owned().into(),
            },
        };
        let entries = [
            link("Headers", "Versions/Current/Headers"),
            link("Versions/Current", "A"),
            link("a", "b"),
            link("b", "a"),
        ];
        let end = |path: &str, target: &str| follow(&entries, Path::new(path), Path::new(target));
        assert_eq!(
            end("Headers", "Versions/Current/Headers"),
            Path::new("Versions/A/Headers")
        );
        assert_eq!(end("x/y", "../Versions/./A"), Path::new("Versions/A"));
        end("a", "b");
    }
}
