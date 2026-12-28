#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

const MAX_WAIT: Duration = Duration::from_secs(10);
const MAX_PASSING: Duration = Duration::from_secs(2);
const LEFT_OVER_AFTER: Duration = Duration::from_secs(60);
const PREFIX: &str = ".aed-";
const BACKUP: &str = "bak";

#[derive(Debug)]
pub struct Locked {
    file: File,
}

pub fn open(path: &Path, is_locking: bool) -> io::Result<Locked> {
    let deadline = Instant::now() + MAX_WAIT;
    let mut unopened_since = None;
    loop {
        let file = match system::open(path) {
            Err(error)
                if unopened_since.get_or_insert_with(Instant::now).elapsed() < MAX_PASSING
                    && system::is_passing(&error, path) =>
            {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            result => result?,
        };
        unopened_since = None;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("is not a regular file"));
        }
        if !is_locking {
            return Ok(Locked { file });
        }
        let mut pause = Duration::from_micros(200);
        while !system::lock(&file)? {
            if Instant::now() > deadline {
                return Err(io::Error::other("is locked by another program"));
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(20));
        }
        if system::is_same_file(&file, path)? {
            return Ok(Locked { file });
        }
    }
}

pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    let start = Instant::now();
    let is_ours = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with(PREFIX)
    };
    loop {
        let result = fs::canonicalize(path);
        let is_passing = match &result {
            Ok(real) => is_ours(real) && !is_ours(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => system::is_passing(error, path),
        };
        if !is_passing || start.elapsed() > MAX_PASSING {
            return result;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn is_same(a: &Path, b: &Path) -> bool {
    let is_shared = |file: &File| system::link_count(file) > 1;
    let file = system::open(a).ok().filter(is_shared);
    file.is_some_and(|file| system::is_same_file(&file, b).unwrap_or(false))
}

impl Locked {
    pub fn read(&mut self, max: u64) -> io::Result<Vec<u8>> {
        let length = self.file.metadata()?.len();
        if length > max {
            return Err(io::Error::other(format!(
                "is over {} MB, the limit",
                max / 1024 / 1024
            )));
        }
        let mut bytes = Vec::with_capacity(length as usize + 1);
        self.file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub fn is_read_only(&self, path: &Path) -> io::Result<bool> {
        system::is_read_only(&self.file, path)
    }

    pub fn link_count(&self) -> u64 {
        system::link_count(&self.file)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub path: &'a Path,
    pub before: Option<&'a [u8]>,
    pub after: Option<&'a [u8]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Untouched,
    Restored,
    NotRestored {
        backup: Option<PathBuf>,
        reason: String,
    },
}

#[derive(Debug)]
pub enum Failure {
    Changed(Vec<usize>),
    Prepare {
        index: usize,
        error: io::Error,
    },
    Write {
        index: usize,
        error: io::Error,
        outcomes: Vec<Outcome>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Create(usize),
    Fill(usize),
    CopyMetadata(usize),
    Backup(usize),
    Compare,
    Replace(usize),
    Replaced(usize),
    Restore(usize),
}

pub type Hook<'a> = &'a mut dyn FnMut(Step) -> io::Result<()>;

#[derive(Debug, Default)]
struct Prepared {
    new: Option<PathBuf>,
    backup: Option<PathBuf>,
}

impl Prepared {
    fn clean(&self) {
        for path in self.new.iter().chain(&self.backup) {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn write(changes: &[Change], others: &[(&Path, &[u8])], hook: Hook) -> Result<(), Failure> {
    let signals = system::Signals::hold();
    let mut directories = Vec::new();
    let mut prepared: Vec<Prepared> = Vec::new();
    let clean = |prepared: &[Prepared], directories: &[PathBuf]| {
        for one in prepared {
            one.clean();
        }
        for directory in directories.iter().rev() {
            let _ = fs::remove_dir(directory);
        }
    };
    for (index, change) in changes.iter().enumerate() {
        let mut one = Prepared::default();
        let result = prepare(index, change, &mut one, &mut directories, hook);
        prepared.push(one);
        if let Err(error) = result {
            clean(&prepared, &directories);
            return Err(Failure::Prepare { index, error });
        }
    }
    let changed = match hook(Step::Compare) {
        Ok(()) => changed_since(changes, others),
        Err(_) => vec![0],
    };
    if !changed.is_empty() || signals.is_pending() {
        clean(&prepared, &directories);
        drop(signals);
        return Err(Failure::Changed(changed));
    }
    for (index, change) in changes.iter().enumerate() {
        let one = &prepared[index];
        let result =
            hook(Step::Replace(index)).and_then(|()| match (one.new.as_deref(), change.before) {
                (Some(new), Some(_)) => system::replace(change.path, new, one.backup.as_deref()),
                (Some(new), None) => system::place_new(new, change.path),
                (None, _) => {
                    let backup = one.backup.as_deref().expect("it was prepared");
                    system::move_away(change.path, backup)
                }
            });
        let result = result.and_then(|()| match hook(Step::Replaced(index)) {
            Ok(()) => Ok(()),
            Err(error) => {
                restore(index, change, one, hook);
                Err(error)
            }
        });
        if let Err(error) = result {
            let mut outcomes = vec![Outcome::Untouched; changes.len()];
            let is_as_before = match change.before {
                Some(before) => fs::read(change.path).is_ok_and(|now| now == before),
                None => true,
            };
            if !is_as_before {
                outcomes[index] = Outcome::NotRestored {
                    backup: one.backup.clone().filter(|backup| backup.exists()),
                    reason: "the step failed half way".to_owned(),
                };
            }
            for index in (0..index).rev() {
                outcomes[index] = restore(index, &changes[index], &prepared[index], hook);
            }
            for (one, outcome) in prepared.iter_mut().zip(&outcomes) {
                if matches!(outcome, Outcome::NotRestored { .. }) {
                    one.backup = None;
                }
            }
            clean(&prepared, &directories);
            return Err(Failure::Write {
                index,
                error,
                outcomes,
            });
        }
    }
    clean(&prepared, &[]);
    Ok(())
}

fn prepare(
    index: usize,
    change: &Change,
    prepared: &mut Prepared,
    directories: &mut Vec<PathBuf>,
    hook: Hook,
) -> io::Result<()> {
    let Some(after) = change.after else {
        system::check_replaceable(change.path)?;
        prepared.backup = Some(beside(change.path, BACKUP));
        return Ok(());
    };
    let parent = change.path.parent().unwrap_or(Path::new("."));
    if change.before.is_none() {
        make_directories(parent, directories)?;
    } else {
        system::check_replaceable(change.path)?;
    }
    hook(Step::Create(index))?;
    let path = beside(change.path, "tmp");
    let mut file = system::create(&path, change.before.is_some())?;
    prepared.new = Some(path.clone());
    hook(Step::Fill(index))?;
    file.write_all(after)?;
    if change.before.is_some() {
        hook(Step::CopyMetadata(index))?;
        system::copy_metadata(change.path, &file)?;
    }
    system::sync(&file)?;
    drop(file);
    if change.before.is_some() {
        hook(Step::Backup(index))?;
        let backup = beside(change.path, BACKUP);
        if system::back_up(change.path, &backup)? {
            prepared.backup = Some(backup);
        }
    }
    Ok(())
}

fn make_directories(path: &Path, made: &mut Vec<PathBuf>) -> io::Result<()> {
    let missing: Vec<&Path> = path.ancestors().take_while(|path| !path.exists()).collect();
    for directory in missing.into_iter().rev() {
        match fs::create_dir(directory) {
            Ok(()) => made.push(directory.to_owned()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    const MAX_NAME: usize = 150;
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = time.map_or(0, |time| time.as_secs());
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let process = std::process::id();
    path.with_file_name(format!(
        "{PREFIX}{seconds}-{process}-{number}-{}.{ending}",
        &name[..end]
    ))
}

fn changed_since(changes: &[Change], others: &[(&Path, &[u8])]) -> Vec<usize> {
    let is_same = |path: &Path, before: Option<&[u8]>| match before {
        Some(before) => fs::read(path).is_ok_and(|now| now == before),
        None => fs::symlink_metadata(path).is_err(),
    };
    let of_changes = changes
        .iter()
        .map(|change| is_same(change.path, change.before));
    let of_others = others
        .iter()
        .map(|(path, before)| is_same(path, Some(before)));
    let all = of_changes.chain(of_others).enumerate();
    all.filter(|(_, is_same)| !is_same)
        .map(|(index, _)| index)
        .collect()
}

fn restore(index: usize, change: &Change, prepared: &Prepared, hook: Hook) -> Outcome {
    let result = hook(Step::Restore(index)).and_then(|()| {
        let is_ours = match change.after {
            Some(after) => fs::read(change.path)? == after,
            None => fs::symlink_metadata(change.path).is_err(),
        };
        if !is_ours {
            return Err(io::Error::other(
                "another program has changed it in the meantime",
            ));
        }
        match (&prepared.backup, change.before) {
            (Some(backup), _) => system::rename_over(backup, change.path),
            (None, None) => fs::remove_file(change.path),
            (None, Some(before)) => fs::write(change.path, before),
        }
    });
    match result {
        Ok(()) => Outcome::Restored,
        Err(error) => Outcome::NotRestored {
            backup: prepared.backup.clone().filter(|backup| backup.exists()),
            reason: error.to_string(),
        },
    }
}

pub fn left_over(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.as_secs());
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some(rest) = name.strip_prefix(PREFIX) else {
                return false;
            };
            let time = rest.split('-').next().and_then(|time| time.parse().ok());
            name.ends_with(&format!(".{BACKUP}"))
                && time.is_some_and(|time: u64| time + LEFT_OVER_AFTER.as_secs() < now)
        })
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}
