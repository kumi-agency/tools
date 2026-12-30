use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::diff::vcs::{Found, GIT_VARIABLES};
use crate::model::{Error, ErrorCode};

static OPTIONS: Mutex<Vec<OsString>> = Mutex::new(Vec::new());
static CALLED_IN: OnceLock<PathBuf> = OnceLock::new();

pub fn enter(dir: &Path, given: &[OsString]) -> Result<(), Error> {
    let before = called_in();
    env::set_current_dir(dir).map_err(|error| {
        let dir = dir.display();
        Error::new(ErrorCode::Io, format!("cannot go to '{dir}': {error}"))
    })?;
    let _ = CALLED_IN.set(before);
    let here = env::current_dir().unwrap_or_default();
    if Found::on_disk(&here).is_some() {
        for name in GIT_VARIABLES {
            unsafe { env::remove_var(name) };
        }
    }
    let mut options = OPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    options.extend_from_slice(given);
    Ok(())
}

pub(crate) fn called_in() -> PathBuf {
    let dir = CALLED_IN.get().cloned();
    dir.unwrap_or_else(|| env::current_dir().unwrap_or_default())
}

pub(crate) fn command(args: &[OsString]) -> Vec<OsString> {
    let options = OPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    match args {
        [program, rest @ ..] if ["ard", "aho"].iter().any(|name| program == name) => {
            [std::slice::from_ref(program), &options[..], rest].concat()
        }
        _ => args.to_vec(),
    }
}
