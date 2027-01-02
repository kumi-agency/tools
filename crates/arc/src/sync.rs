use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ash::text::Text;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::{Error, ErrorCode};
use crate::proto::{Lost, Receiver, Sender};
use crate::request::Origin;
use crate::tree::{self, Entry, Stamp, What, folded, is_inside, portable, some};

const PIECE: usize = 256 << 10;
const LEVEL: i32 = 3;
const STAGE: &str = ".arc-receiving-";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub client: String,
    pub host: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
}

impl Source {
    fn is_beside(&self, other: &Self) -> bool {
        (&self.client, self.top()) == (&other.client, other.top())
    }

    fn top(&self) -> &str {
        self.top.as_ref().unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Written {
    schema: u32,
    dir: String,
    source: Option<Source>,
    files: Vec<Mine>,
    #[serde(default)]
    pending: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mine {
    #[serde(flatten)]
    entry: Entry,
    stamp: Option<Stamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

impl Mine {
    fn is_foreign(&self, dir: &Source) -> bool {
        self.source.as_ref().is_some_and(|own| {
            let here = Path::new(&dir.path).join(self.entry.path.as_path());
            let is_it = own.client == dir.client && here == Path::new(&own.path);
            !is_it && !own.is_beside(dir)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Now {
    Missing,
    Folder,
    There(What, Stamp),
    Odd,
}

pub struct Destination {
    pub root: PathBuf,
    list: PathBuf,
    written: Written,
    _lock: File,
}

#[derive(Debug, Default)]
pub struct Plan {
    entries: Vec<Entry>,
    pub wanted: Vec<u32>,
    before: HashMap<usize, Now>,
    modes: Vec<usize>,
    pub delete: Vec<Text>,
    renames: Vec<(PathBuf, PathBuf)>,
    pub unchanged: usize,
    conflicts: Vec<Text>,
    doomed: Vec<(PathBuf, Stamp)>,
}

fn lists() -> Result<PathBuf, Error> {
    let folder = files::state()?.join("written");
    files::private_folder(&folder)?;
    Ok(folder)
}

fn list_of(root: &Path) -> Result<PathBuf, Error> {
    #[cfg(windows)]
    let root = &crate::windows::without_prefix(root);
    let sum = blake3::hash(root.as_os_str().as_encoded_bytes()).to_hex();
    Ok(lists()?.join(format!("{}.json", &sum[..32])))
}

pub fn root_of(file: &Path) -> Result<PathBuf, Error> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    for dir in folder.ancestors() {
        if list_of(dir)?.exists() {
            return Ok(dir.to_owned());
        }
    }
    Ok(folder.to_owned())
}

pub fn real_path(path: &Path) -> Result<PathBuf, Error> {
    let mut missing: Vec<OsString> = Vec::new();
    let mut there = path;
    loop {
        match files::canonical(there) {
            Ok(real) => {
                #[cfg(windows)]
                for name in &missing {
                    crate::windows::check_name(name)?;
                }
                let missing = missing.iter().rev();
                return Ok(missing.fold(real, |path, name| path.join(name)));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (there.parent(), there.file_name()) else {
                    return Err(files::cannot_use(path, &error));
                };
                missing.push(name.to_owned());
                there = parent;
            }
            Err(error) => return Err(files::cannot_use(path, &error)),
        }
    }
}

pub fn replaced(
    dir: &Path,
    origins: &[Origin],
    client: &str,
) -> Result<Option<(Origin, Source)>, Error> {
    let Ok(dir) = files::canonical(dir) else {
        return Ok(None);
    };
    for root in dir.ancestors().filter(|_| !origins.is_empty()) {
        let list = list_of(root)?;
        if !list.exists() {
            continue;
        }
        let is_it = |origin: &&Origin| Path::new(&origin.dir) == root;
        let Some(origin) = origins.iter().find(is_it) else {
            return Ok(None);
        };
        let found = files::load_known::<Owner>(&list).ok().flatten();
        let Some(source) = found.and_then(|found| found.source) else {
            return Ok(None);
        };
        if (&*source.client, &source.path) == (client, &origin.path) {
            return Ok(None);
        }
        let written = files::load::<Written>(&list).ok().flatten();
        let is_same = written.is_none_or(|written| written.state() == origin.state);
        return Ok((!is_same).then(|| (origin.clone(), source)));
    }
    Ok(None)
}

#[derive(Deserialize)]
struct Owner {
    source: Option<Source>,
}

impl Written {
    fn state(&self) -> String {
        let files: Vec<&Entry> = self.files.iter().map(|mine| &mine.entry).collect();
        let all = serde_json::to_vec(&(files, &self.pending)).unwrap_or_default();
        blake3::hash(&all).to_hex()[..32].to_owned()
    }
}

impl Destination {
    pub fn state(&self) -> String {
        self.written.state()
    }

    pub fn open(root: PathBuf) -> Result<Self, Error> {
        if root.exists() && !root.is_dir() {
            return Err(files::missing_directory(&root, &tree::shown(&root)));
        }
        let list = list_of(&root)?;
        let lock = files::lock(&list.with_extension("lock"), false)?;
        let lock = lock.ok_or_else(|| {
            let message = format!(
                "another call of arc writes into {} at this moment",
                tree::shown(&root)
            );
            Error::new(ErrorCode::Running, message)
        })?;
        let written = match files::load_known(&list) {
            Err(error) if error.code == ErrorCode::State => return Err(error),
            written => written.ok().flatten().unwrap_or_default(),
        };
        Ok(Self {
            root,
            list,
            written,
            _lock: lock,
        })
    }

    pub fn others(&self, entries: &[Entry], source: &Source, all: bool) -> Vec<Text> {
        let new: HashSet<&Text> = entries.iter().map(|entry| &entry.path).collect();
        let known = self.written.files.iter();
        let known = known.filter(|mine| all || !mine.is_foreign(source));
        let known = known.map(|mine| &mine.entry);
        let known = known.chain(&self.written.pending).map(|entry| &entry.path);
        let others: BTreeSet<&Text> = known.filter(|path| !new.contains(path)).collect();
        others.into_iter().cloned().collect()
    }

    pub fn of_another(&self, plan: &Plan, source: &Source, is_file: bool) -> Option<Another<'_>> {
        let changes = plan.changes();
        let before = self.written.source.as_ref();
        if is_file {
            let path = &plan.entries.first()?.path;
            let mut files = self.written.files.iter();
            let mine = files.find(|mine| mine.entry.path == *path);
            if mine.is_none() && !self.written.pending.iter().any(|it| it.path == *path) {
                return None;
            }
            let own = mine.and_then(|mine| mine.source.as_ref());
            let before = own.or(before)?;
            let there = match own {
                Some(own) => PathBuf::from(&own.path),
                None => Path::new(&before.path).join(path.as_path()),
            };
            let is_it = before.client == source.client && there == Path::new(&source.path);
            let is_same = is_it || before.is_beside(source);
            return (!is_same).then_some(Another { before, changes });
        }
        if let Some(before) = before
            && (&before.client, &before.path) != (&source.client, &source.path)
        {
            return Some(Another { before, changes });
        }
        let changed: HashSet<&Text> = changes.iter().collect();
        let foreign = self
            .written
            .files
            .iter()
            .filter(|mine| mine.is_foreign(source) && changed.contains(&mine.entry.path));
        let foreign: Vec<&Mine> = foreign.collect();
        Some(Another {
            before: foreign.first()?.source.as_ref()?,
            changes: foreign.iter().map(|mine| mine.entry.path.clone()).collect(),
        })
    }

    fn now(&self, path: &Path, known: &HashMap<&Text, (Option<Stamp>, &What)>) -> io::Result<Now> {
        let whole = self.root.join(path);
        let metadata = match whole.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Now::Missing);
            }
            Err(error) => return Err(error),
        };
        if metadata.is_dir() {
            return Ok(Now::Folder);
        }
        let stamp = Stamp::of(&whole, &metadata);
        if metadata.is_symlink() {
            let target = portable(&fs::read_link(&whole)?);
            return Ok(Now::There(What::Link { target }, stamp));
        }
        if !metadata.is_file() {
            return Ok(Now::Odd);
        }
        let known = known.get(&Text(path.as_os_str().to_owned()));
        let sum = match known {
            Some((Some(known), What::File { sum, .. })) if *known == stamp => sum.clone(),
            _ => tree::sum_of(&whole)?,
        };
        let what = What::File {
            size: metadata.len(),
            is_executable: tree::is_executable(&metadata),
            sum,
        };
        Ok(Now::There(what, stamp))
    }

    pub fn plan(&self, entries: Vec<Entry>, gone: Vec<Text>) -> Result<Plan, Error> {
        #[cfg(windows)]
        check_names(&entries)?;
        let odd = |entry: &&Entry| !is_inside(entry.path.as_path());
        if let Some(odd) = entries.iter().find(odd) {
            let path = tree::shown(odd.path.as_path());
            let message = format!("'{path}' is no path below a directory");
            return Err(Error::new(ErrorCode::Path, message));
        }
        tree::check_links(&entries)?;
        let failed =
            |path: &Path, error: io::Error| files::cannot_use(&self.root.join(path), &error);
        let mut known: HashMap<&Text, (Option<Stamp>, &What)> = HashMap::new();
        for mine in &self.written.files {
            known.insert(&mine.entry.path, (mine.stamp, &mine.entry.what));
        }
        let mut pending: HashMap<&Text, &What> = HashMap::new();
        for entry in &self.written.pending {
            pending.insert(&entry.path, &entry.what);
        }
        let is_mine = |path: &Text, now: &What| {
            let known = known.get(path).map(|(_, what)| *what);
            let mut both = known.into_iter().chain(pending.get(path).copied());
            both.any(|mine| mine.is_same(now))
        };
        let mut plan = Plan::default();

        let is_folded = self.is_folded();
        let mut names: HashMap<OsString, &Path> = HashMap::new();
        if is_folded {
            let same = |one: &Path, other: &Path| {
                let message = format!(
                    "the system there does not tell {} from {}, so only one of them could be there",
                    tree::shown(one),
                    tree::shown(other)
                );
                Err(Error::new(ErrorCode::Path, message))
            };
            let mut folders: HashMap<OsString, &Path> = HashMap::new();
            for entry in &entries {
                let path = entry.path.as_path();
                if let Some(other) = names.insert(folded(path), path) {
                    return same(other, path);
                }
                for folder in path.ancestors().skip(1) {
                    match folders.insert(folded(folder), folder) {
                        Some(other) if other == folder => break,
                        Some(other) if cfg!(windows) => return same(other, folder),
                        _ => {}
                    }
                }
            }
            for (name, path) in &names {
                if let Some(folder) = folders.get(name) {
                    return same(path, folder);
                }
            }
        }
        for path in gone {
            if let Some(new) = names.get(&folded(path.as_path())) {
                plan.renames.push((path.clone().into(), (*new).to_owned()));
                continue;
            }
            match self.now(path.as_path(), &known) {
                Ok(Now::There(now, stamp)) => {
                    if !is_mine(&path, &now) {
                        plan.conflicts.push(path.clone());
                    }
                    plan.doomed.push((path.clone().into(), stamp));
                    plan.delete.push(path);
                }
                Ok(Now::Missing | Now::Folder | Now::Odd) => {}
                Err(error) => return Err(failed(path.as_path(), error)),
            }
        }

        let goes: HashSet<&Path> = plan.delete.iter().map(Text::as_path).collect();
        let mut goes: HashSet<PathBuf> = goes.into_iter().map(Path::to_owned).collect();
        let mut blocked = Vec::new();
        let mut looked: HashMap<PathBuf, bool> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            let path = entry.path.as_path();
            let folder = path.parent().unwrap_or(Path::new(""));
            if let Some(blocker) = self.blocker(folder, &goes, &mut looked)? {
                plan.conflicts.push(Text(blocker.clone().into_os_string()));
                plan.delete.push(Text(blocker.clone().into_os_string()));
                goes.insert(blocker);
                looked.clear();
            }
            let is_free = folder.ancestors().any(|folder| goes.contains(folder));
            let now = match is_free {
                true => Now::Missing,
                false => self
                    .now(path, &known)
                    .map_err(|error| failed(path, error))?,
            };
            match &now {
                Now::Missing => plan.wanted.push(index as u32),
                Now::There(what, _)
                    if what.is_same(&entry.what) && self.is_right_kind(&entries, entry) =>
                {
                    match *what == entry.what || cfg!(windows) {
                        true => plan.unchanged += 1,
                        false => plan.modes.push(index),
                    }
                    continue;
                }
                Now::There(what, _) => {
                    if !is_mine(&entry.path, what) {
                        plan.conflicts.push(entry.path.clone());
                    }
                    plan.wanted.push(index as u32);
                }
                Now::Folder if self.is_left_empty(path, &goes)? => {
                    plan.wanted.push(index as u32);
                }
                Now::Folder | Now::Odd => blocked.push(path),
            }
            plan.before.insert(index, now);
        }
        if !blocked.is_empty() {
            let message = format!(
                "there is something else than a file in the place of these, which arc never \
                 deletes:{}",
                some(blocked.into_iter())
            );
            return Err(Error::new(ErrorCode::Conflict, message));
        }
        plan.entries = entries;
        Ok(plan)
    }

    fn blocker(
        &self,
        folder: &Path,
        goes: &HashSet<PathBuf>,
        looked: &mut HashMap<PathBuf, bool>,
    ) -> Result<Option<PathBuf>, Error> {
        if looked.contains_key(folder) {
            return Ok(None);
        }
        let mut path = PathBuf::new();
        for part in folder.components() {
            path.push(part);
            if goes.contains(&path) {
                break;
            }
            let whole = self.root.join(&path);
            let Ok(metadata) = whole.symlink_metadata() else {
                break;
            };
            if metadata.is_symlink() {
                let is_inside = files::canonical(&whole)
                    .is_ok_and(|real| real.starts_with(&self.root) && real.is_dir());
                if !is_inside {
                    let message = format!(
                        "{} is a symbolic link there that leads out of the directory, so arc does \
                         not write through it",
                        tree::shown(&path)
                    );
                    return Err(Error::new(ErrorCode::Path, message));
                }
            } else if !metadata.is_dir() {
                return Ok(Some(path));
            }
        }
        looked.insert(folder.to_owned(), true);
        Ok(None)
    }

    fn is_left_empty(&self, folder: &Path, goes: &HashSet<PathBuf>) -> Result<bool, Error> {
        let inside = tree::list_all(&self.root.join(folder))?;
        Ok(inside.iter().all(|path| goes.contains(&folder.join(path))))
    }

    #[cfg(windows)]
    fn is_folded(&self) -> bool {
        true
    }

    #[cfg(unix)]
    fn is_folded(&self) -> bool {
        use std::os::unix::fs::MetadataExt;

        let there = self.root.ancestors().find(|dir| dir.exists());
        let Some(there) = there else { return false };
        for dir in there.ancestors() {
            let (Some(name), Some(parent)) = (dir.file_name(), dir.parent()) else {
                break;
            };
            let name = name.to_string_lossy();
            let upper = name.to_uppercase();
            let other = if upper == name {
                name.to_lowercase()
            } else {
                upper
            };
            if other == name {
                continue;
            }
            let number = |path: &Path| path.metadata().map(|it| (it.dev(), it.ino()));
            return match (number(dir), number(&parent.join(other))) {
                (Ok(own), Ok(other)) => own == other,
                _ => false,
            };
        }
        false
    }

    pub fn write(
        &mut self,
        plan: &Plan,
        from: &mut impl Read,
        source: Option<Source>,
        keeps_others: bool,
    ) -> Result<(), Error> {
        let failed = |path: &Path, error: io::Error| {
            let message = format!("cannot write {}: {error}", tree::shown(path));
            Error::io(message)
        };
        let is_new = !self.root.exists();
        fs::create_dir_all(&self.root).map_err(|error| failed(&self.root, error))?;
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(STAGE) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let stage = Stage(self.root.join(format!("{STAGE}{}", files::random())));
        if !plan.wanted.is_empty() {
            fs::create_dir(&stage.0).map_err(|error| failed(&stage.0, error))?;
        }
        let received = self.receive(plan, from, &stage);
        if received.is_err() && is_new {
            drop(stage);
            let _ = fs::remove_dir(&self.root);
            return received;
        }
        received?;
        self.check_again(plan)?;
        #[cfg(windows)]
        self.check_free(plan)?;

        let pending = plan.wanted.iter().map(|index| *index as usize);
        self.written.pending = pending.map(|index| plan.entries[index].clone()).collect();
        if !keeps_others {
            self.written.source = source.clone();
        }
        self.written.schema = files::FORMAT;
        self.written.dir = self.root.to_string_lossy().into_owned();
        files::save(&self.list, &self.written)?;

        let mut emptied: BTreeSet<PathBuf> = BTreeSet::new();
        for path in &plan.delete {
            let path = path.as_path();
            match remove_file(&self.root.join(path)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(failed(path, error));
                }
                _ => {}
            }
            let folders = path.ancestors().skip(1);
            let folders = folders.filter(|folder| !folder.as_os_str().is_empty());
            emptied.extend(folders.map(Path::to_owned));
        }
        for (old, new) in &plan.renames {
            let renamed = files::rename(&self.root.join(old), &self.root.join(new));
            renamed.map_err(|error| failed(new, error))?;
        }
        for folder in emptied.iter().rev() {
            let _ = fs::remove_dir(self.root.join(folder));
        }
        for index in &plan.wanted {
            let index = *index as usize;
            let path = plan.entries[index].path.as_path();
            let whole = self.root.join(path);
            let staged = stage.0.join(index.to_string());
            let put = || -> io::Result<()> {
                if let Some(folder) = whole.parent() {
                    fs::create_dir_all(folder)?;
                }
                let mut options = fs::OpenOptions::new();
                let options = options.read(true).write(cfg!(windows));
                if let Ok(file) = options.open(&staged)
                    && !staged.is_symlink()
                {
                    file.set_modified(SystemTime::now())?;
                }
                if whole.symlink_metadata().is_ok_and(|now| now.is_dir()) {
                    remove_empty(&whole)?;
                }
                put(&staged, &whole)
            };
            put().map_err(|error| failed(path, error))?;
        }
        #[cfg(unix)]
        for index in &plan.modes {
            use std::os::unix::fs::PermissionsExt;

            let entry = &plan.entries[*index];
            if let What::File { is_executable, .. } = entry.what {
                let whole = self.root.join(entry.path.as_path());
                let changed = whole.metadata().and_then(|metadata| {
                    let mode = metadata.permissions().mode();
                    let mode = match is_executable {
                        true => mode | ((mode & 0o444) >> 2),
                        false => mode & !0o111,
                    };
                    fs::set_permissions(&whole, fs::Permissions::from_mode(mode))
                });
                changed.map_err(|error| failed(entry.path.as_path(), error))?;
            }
        }
        self.remember(plan, source, keeps_others)
    }

    fn receive(&self, plan: &Plan, from: &mut impl Read, stage: &Stage) -> Result<(), Error> {
        let mut changed = Vec::new();
        for index in &plan.wanted {
            let entry = &plan.entries[*index as usize];
            let staged = stage.0.join(index.to_string());
            let received = match &entry.what {
                What::Link { target } => self
                    .link(plan, entry.path.as_path(), target.as_path(), &staged)
                    .map(|()| true)
                    .map_err(Failure::Write),
                What::File {
                    is_executable, sum, ..
                } => receive_file(from, &staged, *is_executable).map(|received| received == *sum),
            };
            match received {
                Ok(true) => {}
                Ok(false) => changed.push(entry.path.as_path()),
                Err(Failure::Read(error)) => {
                    let message =
                        format!("nothing was written, because the files broke off: {error}");
                    return Err(Error::new(ErrorCode::Unreachable, message));
                }
                Err(Failure::Write(error)) => {
                    let path = tree::shown(entry.path.as_path());
                    let message = format!("nothing was written: cannot receive {path}: {error}");
                    return Err(Error::io(message));
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        let message = format!(
            "nothing was written, because these files changed while they were read; try \
             again:{}",
            some(changed.into_iter())
        );
        Err(Error::new(ErrorCode::Changed, message))
    }

    #[cfg(unix)]
    fn link(&self, _: &Plan, _path: &Path, target: &Path, staged: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(target, staged)
    }

    #[cfg(windows)]
    fn link(&self, plan: &Plan, path: &Path, target: &Path, staged: &Path) -> io::Result<()> {
        let is_directory = self.leads_to_directory(&plan.entries, path, target);
        crate::windows::symlink(target, is_directory, staged)
    }

    #[cfg(windows)]
    fn is_right_kind(&self, entries: &[Entry], entry: &Entry) -> bool {
        use std::os::windows::fs::FileTypeExt;

        let What::Link { target } = &entry.what else {
            return true;
        };
        let path = entry.path.as_path();
        let now = self.root.join(path).symlink_metadata();
        now.is_ok_and(|now| {
            now.file_type().is_symlink_dir()
                == self.leads_to_directory(entries, path, target.as_path())
        })
    }

    #[cfg(unix)]
    fn is_right_kind(&self, _: &[Entry], _: &Entry) -> bool {
        true
    }

    #[cfg(windows)]
    fn leads_to_directory(&self, entries: &[Entry], path: &Path, target: &Path) -> bool {
        let end = tree::follow(entries, path, target);
        let is_below = |entry: &Entry| {
            let rest = entry.path.as_path().strip_prefix(&end);
            rest.is_ok_and(|rest| !rest.as_os_str().is_empty())
        };
        entries.iter().any(is_below) || self.root.join(&end).is_dir()
    }

    #[cfg(windows)]
    fn check_free(&self, plan: &Plan) -> Result<(), Error> {
        let replaced = plan.before.iter().filter_map(|(index, now)| {
            let is_file = matches!(now, Now::There(..));
            is_file.then(|| plan.entries[*index].path.as_path())
        });
        let deleted = plan.delete.iter().map(Text::as_path);
        let renamed = plan.renames.iter().map(|(old, _)| old.as_path());
        let mut used: Vec<&Path> = replaced.chain(deleted).chain(renamed).collect();
        used.sort_unstable();
        used.dedup();
        crate::windows::keep_busy(&mut used, |path| self.root.join(path));
        if used.is_empty() {
            return Ok(());
        }
        let message = format!(
            "nothing was written, because these files are in use there, such as by a program that \
             runs, or cannot be changed:{}",
            some(used.into_iter())
        );
        Err(Error::new(ErrorCode::Conflict, message))
    }

    fn check_again(&self, plan: &Plan) -> Result<(), Error> {
        let has_changed = |(index, before): (&usize, &Now)| {
            let path = self.root.join(plan.entries[*index].path.as_path());
            let now = path.symlink_metadata().ok();
            let is_same = match (before, now) {
                (Now::There(_, before), Some(now)) => *before == Stamp::of(&path, &now),
                (Now::Missing, None) | (Now::Folder, Some(_)) => true,
                (Now::Missing, Some(_)) => plan.delete.iter().any(|gone| {
                    plan.entries[*index]
                        .path
                        .as_path()
                        .starts_with(gone.as_path())
                }),
                _ => false,
            };
            (!is_same).then(|| plan.entries[*index].path.as_path())
        };
        let mut changed: Vec<&Path> = plan.before.iter().filter_map(has_changed).collect();
        let doomed = plan.doomed.iter().filter(|(path, before)| {
            let path = self.root.join(path);
            let now = path.symlink_metadata();
            now.is_ok_and(|now| Stamp::of(&path, &now) != *before)
        });
        changed.extend(doomed.map(|(path, _)| path.as_path()));
        if changed.is_empty() {
            return Ok(());
        }
        let message = format!(
            "nothing was written, because these files were changed in the meantime:{}",
            some(changed.into_iter())
        );
        Err(Error::new(ErrorCode::Conflict, message))
    }

    fn remember(
        &mut self,
        plan: &Plan,
        source: Option<Source>,
        keeps_others: bool,
    ) -> Result<(), Error> {
        let mine = |entry: &Entry| {
            let path = self.root.join(entry.path.as_path());
            Mine {
                entry: entry.clone(),
                stamp: path
                    .symlink_metadata()
                    .ok()
                    .map(|now| Stamp::of(&path, &now)),
                source: source.clone().filter(|_| keeps_others),
            }
        };
        let mut files: Vec<Mine> = plan.entries.iter().map(mine).collect();
        let new: HashSet<&Text> = plan.entries.iter().map(|entry| &entry.path).collect();
        let gone: HashSet<&Text> = plan.delete.iter().collect();
        let others = self.written.files.iter().filter(|mine| {
            let is_foreign = || source.as_ref().is_some_and(|dir| mine.is_foreign(dir));
            let path = &mine.entry.path;
            !new.contains(path) && (keeps_others || (is_foreign() && !gone.contains(path)))
        });
        files.extend(others.cloned());
        files.sort_unstable_by(|a, b| a.entry.path.cmp(&b.entry.path));
        self.written = Written {
            schema: files::FORMAT,
            dir: self.root.to_string_lossy().into_owned(),
            source: match keeps_others {
                true => self.written.source.take(),
                false => source,
            },
            files,
            pending: Vec::new(),
        };
        files::save(&self.list, &self.written)
    }
}

impl Plan {
    pub fn entry(&self, index: u32) -> &Entry {
        &self.entries[index as usize]
    }

    pub fn bytes(&self) -> u64 {
        let wanted = self.wanted.iter();
        wanted.map(|index| self.entry(*index).what.size()).sum()
    }

    pub fn is_nothing(&self) -> bool {
        self.wanted.is_empty()
            && self.modes.is_empty()
            && self.delete.is_empty()
            && self.renames.is_empty()
    }

    fn changes(&self) -> Vec<Text> {
        let wanted = self.wanted.iter().map(|index| *index as usize);
        let changed = wanted.chain(self.modes.iter().copied());
        let changed = changed.map(|index| self.entries[index].path.clone());
        let renamed = self.renames.iter();
        let renamed = renamed.map(|(old, _)| Text(old.clone().into_os_string()));
        let gone = self.delete.iter().cloned();
        let all: BTreeSet<Text> = gone.chain(changed).chain(renamed).collect();
        all.into_iter().collect()
    }

    pub fn conflict(&self, place: &str) -> Option<Error> {
        if self.conflicts.is_empty() {
            return None;
        }
        let paths = self.conflicts.iter().map(Text::as_path);
        let message = format!(
            "nothing was written, because these files were changed {place}, or are not from \
             arc:{}\nto replace or delete them all the same: --force",
            some(paths)
        );
        Some(Error::new(ErrorCode::Conflict, message))
    }

    pub fn summary(&self) -> Summary {
        let paths = |indices: &mut dyn Iterator<Item = usize>| {
            indices
                .map(|index| self.entries[index].path.clone())
                .collect()
        };
        Summary {
            sent: paths(&mut self.wanted.iter().map(|index| *index as usize)),
            modes: paths(&mut self.modes.iter().copied()),
            deleted: self.delete.clone(),
            unchanged: self.unchanged,
            bytes: self.bytes(),
        }
    }
}

pub struct Another<'a> {
    pub before: &'a Source,
    pub changes: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub sent: Vec<Text>,
    pub modes: Vec<Text>,
    pub deleted: Vec<Text>,
    pub unchanged: usize,
    pub bytes: u64,
}

struct Stage(PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn remove_empty(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        remove_empty(&entry?.path())?;
    }
    fs::remove_dir(folder)
}

#[cfg(unix)]
fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}
#[cfg(windows)]
use crate::windows::remove_file;

#[cfg(windows)]
fn check_names(entries: &[Entry]) -> Result<(), Error> {
    let problem = |entry: &Entry| match entry.path.0.to_str() {
        Some(path) => path
            .split('/')
            .find_map(|part| crate::windows::problem_of(part.as_ref())),
        None => Some("is no text"),
    };
    let odd = |entry: &&Entry| problem(entry).is_some();
    let odd: Vec<&Entry> = entries.iter().filter(odd).collect();
    let Some(first) = odd.first() else {
        return Ok(());
    };
    let message = format!(
        "nothing was written, because Windows cannot have files with these names:{}\nthe first one \
         {}\nto leave them out: --exclude PATTERN",
        some(odd.iter().map(|entry| entry.path.as_path())),
        problem(first).unwrap_or_default(),
    );
    Err(Error::new(ErrorCode::Path, message))
}

#[cfg(windows)]
fn put(staged: &Path, whole: &Path) -> io::Result<()> {
    if whole.is_symlink() {
        remove_file(whole)?;
    }
    match files::rename(staged, whole) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices && !staged.is_symlink() => {
            let name = whole.file_name().unwrap_or_default().to_string_lossy();
            let beside = whole.with_file_name(format!(".{name}.{}", files::unique()));
            let copied = fs::copy(staged, &beside).map(drop);
            let result = copied.and_then(|()| files::rename(&beside, whole));
            result.inspect_err(|_| drop(fs::remove_file(&beside)))
        }
        result => result,
    }
}

#[cfg(unix)]
fn put(staged: &Path, whole: &Path) -> io::Result<()> {
    match fs::rename(staged, whole) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            let name = whole.file_name().unwrap_or_default().to_string_lossy();
            let beside = whole.with_file_name(format!(".{name}.{}", files::unique()));
            let copied = match fs::read_link(staged) {
                Ok(target) => std::os::unix::fs::symlink(target, &beside),
                Err(_) => fs::copy(staged, &beside).map(drop),
            };
            let result = copied.and_then(|()| fs::rename(&beside, whole));
            result.inspect_err(|_| drop(fs::remove_file(&beside)))
        }
        result => result,
    }
}

enum Failure {
    Read(io::Error),
    Write(io::Error),
}

fn receive_file(from: &mut impl Read, to: &Path, is_executable: bool) -> Result<String, Failure> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        let mode = if is_executable { 0o777 } else { 0o666 };
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    }
    #[cfg(windows)]
    let _ = is_executable;
    let file = options.open(to);
    let mut file = file.map_err(Failure::Write)?;
    let mut sum = blake3::Hasher::new();
    let mut piece = vec![0; PIECE];
    loop {
        let mut length = [0; 4];
        from.read_exact(&mut length).map_err(Failure::Read)?;
        let length = u32::from_le_bytes(length) as usize;
        if length == 0 {
            return Ok(sum.finalize().to_hex().to_string());
        }
        let piece = piece
            .get_mut(..length)
            .ok_or_else(|| Failure::Read(io::Error::other("a piece is longer than it may be")))?;
        from.read_exact(piece).map_err(Failure::Read)?;
        sum.update(piece);
        file.write_all(piece).map_err(Failure::Write)?;
    }
}

pub fn send(root: &Path, entries: &[&Entry], to: &Sender) -> io::Result<u64> {
    let mut pieces = Pieces::new(to);
    let mut stream = zstd::Encoder::new(&mut pieces, LEVEL)?;
    let mut piece = vec![0; PIECE];
    for entry in entries {
        if matches!(entry.what, What::Link { .. }) {
            continue;
        }
        if let Ok(mut file) = File::open(root.join(entry.path.as_path())) {
            while let Ok(length @ 1..) = file.read(&mut piece) {
                stream.write_all(&(length as u32).to_le_bytes())?;
                stream.write_all(&piece[..length])?;
            }
        }
        stream.write_all(&[0; 4])?;
    }
    stream.finish()?;
    pieces.flush()?;
    Ok(pieces.sent)
}

pub struct Pieces<'a> {
    to: &'a Sender,
    waiting: Vec<u8>,
    sent: u64,
}

impl<'a> Pieces<'a> {
    const SIZE: usize = 64 << 10;

    pub fn new(to: &'a Sender) -> Self {
        Self {
            to,
            waiting: Vec::new(),
            sent: 0,
        }
    }
}

impl Write for Pieces<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.waiting.extend(bytes);
        if self.waiting.len() >= Self::SIZE {
            self.flush()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let waiting = std::mem::take(&mut self.waiting);
        if waiting.is_empty() {
            return Ok(());
        }
        self.sent += waiting.len() as u64;
        self.to.data(&waiting)
    }
}

pub fn incoming(from: &mut Receiver) -> io::Result<impl Read> {
    struct Frames<'a> {
        from: &'a mut Receiver,
        waiting: io::Cursor<Vec<u8>>,
    }
    impl Read for Frames<'_> {
        fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
            loop {
                let count = self.waiting.read(to)?;
                if count > 0 || to.is_empty() {
                    return Ok(count);
                }
                let next = self.from.data().map_err(|lost| match lost {
                    Lost::Broken => io::Error::other("something else came instead"),
                    Lost::Gone | Lost::Late => io::Error::other("the connection was lost"),
                })?;
                self.waiting = io::Cursor::new(next);
            }
        }
    }
    let frames = Frames {
        from,
        waiting: io::Cursor::default(),
    };
    Ok(zstd::Decoder::new(frames)?.single_frame())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_of_the_first_version_is_known() {
        let written: Written =
            files::check_format(include_str!("../tests/formats/early/written.json"));
        assert_eq!((written.files.len(), written.pending.len()), (3, 1));
        for mine in &written.files {
            match mine.entry.what {
                What::File { .. } | What::Link { .. } => {}
            }
        }
    }
}
