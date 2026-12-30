use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Note;
use crate::model::{Error, ErrorCode};
use crate::private::{check_owner, create_folder, hide_folder, open, replace, state_folder};

const SWEEP_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const NEXT: &str = "next";
const SWEPT: &str = "swept";

pub fn now() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs())
}

#[derive(Debug, Default)]
pub struct Read {
    pub notes: Vec<Note>,
    pub errors: Vec<String>,
}

pub struct Store {
    state: PathBuf,
    folder: PathBuf,
}

pub struct Locked<'a> {
    store: &'a Store,
    _lock: File,
}

impl Store {
    pub fn open() -> Result<Self, Error> {
        let state = state_folder("ard")?;
        Ok(Self {
            folder: state.join("notes"),
            state,
        })
    }

    fn failed(&self, error: &io::Error) -> Error {
        let folder = self.folder.display();
        let message = format!(
            "cannot use '{folder}', where notes are: {error}; ARD_STATE_DIR can name another \
             folder for them"
        );
        Error::new(ErrorCode::Io, message)
    }

    fn exists(&self) -> Result<bool, Error> {
        match check_owner(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            result => result.map(|()| true).map_err(|error| self.failed(&error)),
        }
    }

    pub fn read(&self, session: &str, read: &mut Read) -> Result<(), Error> {
        if !self.exists()? {
            return Ok(());
        }
        let entries = match fs::read_dir(self.folder.join(session)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            entries => entries.map_err(|error| self.failed(&error))?,
        };
        let now = now();
        for entry in entries {
            let path = entry.map_err(|error| self.failed(&error))?.path();
            if path.extension() != Some(OsStr::new("json")) {
                continue;
            }
            match read_note(&path) {
                Ok(Some(note)) if note.session == session && note.expires > now => {
                    read.notes.push(note);
                }
                Ok(_) => {}
                Err(error) => read.errors.push(error),
            }
        }
        Ok(())
    }

    pub fn find(&self, id: &str) -> Result<Option<Note>, Error> {
        if !self.exists()? {
            return Ok(None);
        }
        for folder in self.sessions().map_err(|error| self.failed(&error))? {
            let note = read_note(&folder.join(format!("{id}.json")));
            let note = note.map_err(|error| Error::new(ErrorCode::Io, error))?;
            if let Some(note) = note.filter(|note| note.expires > now()) {
                return Ok(Some(note));
            }
        }
        Ok(None)
    }

    fn sessions(&self) -> io::Result<Vec<PathBuf>> {
        let mut folders = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            }
        }
        Ok(folders)
    }

    pub fn lock(&self) -> Result<Locked<'_>, Error> {
        let lock = || {
            if let Some(above) = self.state.parent() {
                fs::create_dir_all(above)?;
            }
            for folder in [&self.state, &self.folder] {
                create_folder(folder)?;
                hide_folder(folder)?;
            }
            let lock = open(
                &self.folder.join("lock"),
                File::options().read(true).append(true),
            )?;
            lock.lock()?;
            Ok(lock)
        };
        let lock = lock().map_err(|error: io::Error| self.failed(&error))?;
        let locked = Locked {
            store: self,
            _lock: lock,
        };
        locked.sweep();
        Ok(locked)
    }
}

impl Locked<'_> {
    pub fn take_numbers(&self, count: u64) -> Result<u64, Error> {
        let store = self.store;
        let path = store.folder.join(NEXT);
        let take = || {
            let next = match fs::read_to_string(&path) {
                Ok(text) => text.trim().parse().ok(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            };
            let next = match next {
                Some(next) => next,
                None => self.highest()? + 1,
            };
            let text = (next + count).to_string();
            replace(&path, &store.folder.join("next.new"), text.as_bytes())?;
            Ok(next)
        };
        take().map_err(|error| store.failed(&error))
    }

    fn highest(&self) -> io::Result<u64> {
        let mut highest = 0;
        for folder in self.store.sessions()? {
            for entry in fs::read_dir(folder)? {
                let path = entry?.path();
                let name = path.file_stem().and_then(OsStr::to_str);
                let number = name.and_then(|name| name.strip_prefix('n')?.parse().ok());
                highest = highest.max(number.unwrap_or(0));
            }
        }
        Ok(highest)
    }

    pub fn write(&self, note: &Note) -> Result<(), Error> {
        let folder = self.store.folder.join(&note.session);
        let write = || {
            create_folder(&folder)?;
            let bytes = serde_json::to_vec(note)?;
            let path = folder.join(format!("{}.json", note.id));
            replace(&path, &folder.join("new"), &bytes)
        };
        write().map_err(|error: io::Error| self.store.failed(&error))
    }

    pub fn remove(&self, note: &Note) -> Result<(), Error> {
        let folder = self.store.folder.join(&note.session);
        let removed = fs::remove_file(folder.join(format!("{}.json", note.id)));
        let _ = fs::remove_dir(&folder);
        removed.map_err(|error| self.store.failed(&error))
    }

    fn sweep(&self) {
        let mark = self.store.folder.join(SWEPT);
        let last = fs::metadata(&mark).and_then(|metadata| metadata.modified());
        let age = last.ok().and_then(|last| last.elapsed().ok());
        if age.is_some_and(|age| age < SWEEP_EVERY) {
            return;
        }
        let now = now();
        for folder in self.store.sessions().unwrap_or_default() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let note = read_note(&entry.path());
                if let Ok(Some(note)) = note
                    && note.expires <= now
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(&folder);
        }
        let _ = replace(&mark, &mark.with_extension("new"), b"");
    }
}

fn read_note(path: &Path) -> Result<Option<Note>, String> {
    let failed = |error: &dyn std::fmt::Display| {
        let path = path.display();
        format!("the note in '{path}' cannot be read: {error}")
    };
    let bytes = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes.map_err(|error| failed(&error))?,
    };
    let note = serde_json::from_slice(&bytes);
    note.map(Some).map_err(|error| failed(&error))
}
