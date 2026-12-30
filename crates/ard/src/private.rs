use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::model::{Error, ErrorCode};

#[cfg(unix)]
pub fn create_folder(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    match fs::DirBuilder::new().mode(0o700).create(folder) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => check_owner(folder),
    }
}

#[cfg(unix)]
pub fn check_owner(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let metadata = folder.symlink_metadata()?;
    let user = unsafe { libc::geteuid() };
    if !metadata.is_dir() || metadata.uid() != user || metadata.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "it is not a folder that only you can change",
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub fn hide_folder(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mode = folder.symlink_metadata()?.permissions().mode();
    match mode & 0o077 {
        0 => Ok(()),
        _ => fs::set_permissions(folder, fs::Permissions::from_mode(0o700)),
    }
}

pub fn open(path: &Path, options: &mut fs::OpenOptions) -> io::Result<fs::File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options.create(true).open(path)
}

pub fn replace(path: &Path, beside: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let mut options = fs::OpenOptions::new();
    options.write(true).truncate(true);
    open(beside, &mut options)?.write_all(bytes)?;
    fs::rename(beside, path)
}

#[cfg(not(unix))]
pub fn create_folder(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)
}

#[cfg(not(unix))]
pub fn check_owner(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(not(unix))]
pub fn hide_folder(_: &Path) -> io::Result<()> {
    Ok(())
}

pub fn state_folder(tool: &str) -> Result<PathBuf, Error> {
    let variable = |name: &str| env::var_os(name).map(PathBuf::from);
    folder_of(tool, variable)
}

fn folder_of(tool: &str, variable: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf, Error> {
    let variable = |name: &str| variable(name).filter(|path| !path.as_os_str().is_empty());
    let own = format!("{}_STATE_DIR", tool.to_ascii_uppercase());
    if let Some(folder) = variable(&own) {
        return match folder.is_absolute() {
            true => Ok(folder),
            false => {
                let message = format!("{own} has to be a whole path");
                Err(Error::new(ErrorCode::Usage, message))
            }
        };
    }
    let given = |name| variable(name).filter(|path| path.is_absolute());
    let folder = match cfg!(windows) {
        true => given("LOCALAPPDATA"),
        false => given("XDG_STATE_HOME").or_else(|| Some(given("HOME")?.join(".local/state"))),
    };
    folder.map(|folder| folder.join(tool)).ok_or_else(|| {
        let message = format!("there is no HOME to keep this in; set {own} to a folder");
        Error::new(ErrorCode::Io, message)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn each_tool_has_its_folder_for_state() {
        let of = |tool: &str, vars: &[(&str, &str)]| {
            let found = folder_of(tool, |name| {
                let found = vars.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| value.into())
            });
            found.map(|path| path.to_str().unwrap().to_owned())
        };
        let home = ("HOME", "/h");
        let xdg = ("XDG_STATE_HOME", "/x");
        let own = ("ARD_STATE_DIR", "/own");
        assert_eq!(of("ard", &[home]).unwrap(), "/h/.local/state/ard");
        assert_eq!(of("aho", &[home, xdg, own]).unwrap(), "/x/aho");
        assert_eq!(
            of("aho", &[home, ("XDG_STATE_HOME", "x")]).unwrap(),
            "/h/.local/state/aho"
        );
        assert_eq!(of("ard", &[home, xdg, own]).unwrap(), "/own");
        assert!(of("ard", &[home, ("ARD_STATE_DIR", "own")]).is_err());
        assert!(of("aho", &[]).is_err());
    }
}
