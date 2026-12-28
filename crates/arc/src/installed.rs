use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::files::{self, RUNNERS};
use crate::model::VERSION;

pub const INSTALL: &str = "__install";
pub const INSTALLED: &str = "arc: installed";
const PROGRAM: &str = if cfg!(windows) { "arc.exe" } else { "arc" };
const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const USED: &str = "used";
#[cfg(windows)]
const ASIDE: &str = "old-";
pub const NEW: &str = "new-";

pub fn install_self(sum: Option<&str>) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|error| error.to_string())?;
    let content = fs::read(&path).map_err(|error| error.to_string())?;
    if sum != Some(blake3::hash(&content).to_hex().as_str()) {
        return Err("the file has not arrived as it was sent".to_owned());
    }
    let folder = path.parent().ok_or("it is in no folder")?;
    let runner = folder.join(PROGRAM);
    if fs::read(&runner).ok().as_ref() != Some(&content) {
        put(&path, &runner).map_err(|error| error.to_string())?;
    }
    touch(folder);
    println!("{INSTALLED}");
    Ok(())
}

#[cfg(unix)]
fn put(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
fn put(from: &Path, to: &Path) -> io::Result<()> {
    let Err(error) = fs::rename(from, to) else {
        return Ok(());
    };
    let aside = to.with_file_name(format!("{ASIDE}{}.exe", files::unique()));
    if fs::rename(to, &aside).is_err() {
        return Err(error);
    }
    files::rename(from, to).inspect_err(|_| drop(fs::rename(&aside, to)))
}

pub fn note_use() {
    let path = std::env::current_exe().ok();
    if let Some(folder) = path.as_deref().and_then(Path::parent)
        && is_runner(folder)
    {
        touch(folder);
    }
}

fn touch(folder: &Path) {
    let file = File::create(folder.join(USED));
    let _ = file.and_then(|file| file.set_modified(SystemTime::now()));
}

fn is_runner(folder: &Path) -> bool {
    let all = files::home().map(|home| home.join(RUNNERS));
    all.is_ok_and(|all| folder.parent() == Some(&all))
}

pub fn delete_old(is_needed: impl Fn(&str) -> bool) {
    if files::is_shared() {
        return;
    }
    let Ok(all) = files::home().map(|home| home.join(RUNNERS)) else {
        return;
    };
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let folder = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        #[cfg(windows)]
        delete_aside(&folder);
        let is_old = files::age(&folder.join(USED)).is_some_and(|age| age > KEPT);
        if is_old && name != VERSION && !is_needed(&name) {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(windows)]
fn delete_aside(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_left = name.starts_with(NEW)
            && files::age(&entry.path()).is_some_and(|age| age > Duration::from_secs(3600));
        if name.starts_with(ASIDE) || is_left {
            let _ = fs::remove_file(entry.path());
        }
    }
}
