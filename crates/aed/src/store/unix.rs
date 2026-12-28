use std::ffi::CString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::Path;

fn check(result: libc::c_int) -> io::Result<()> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn open(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(libc::O_NONBLOCK);
    options.open(path)
}

pub fn is_passing(_error: &io::Error, _path: &Path) -> bool {
    false
}

pub fn lock(file: &File) -> io::Result<bool> {
    match check(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }) {
        Ok(()) => Ok(true),
        Err(error) => match error.raw_os_error() {
            Some(libc::EWOULDBLOCK) => Ok(false),
            Some(libc::EINTR) => Ok(false),
            _ => Ok(true),
        },
    }
}

pub fn is_same_file(file: &File, path: &Path) -> io::Result<bool> {
    let (open, now) = (file.metadata()?, fs::metadata(path)?);
    Ok((open.dev(), open.ino()) == (now.dev(), now.ino()))
}

pub fn is_read_only(file: &File, path: &Path) -> io::Result<bool> {
    if file.metadata()?.mode() & 0o222 == 0 {
        return Ok(true);
    }
    let path = CString::new(path.as_os_str().as_bytes())?;
    Ok(unsafe { libc::access(path.as_ptr(), libc::W_OK) } != 0)
}

pub fn link_count(file: &File) -> u64 {
    file.metadata().map_or(1, |metadata| metadata.nlink())
}

pub fn create(path: &Path, is_replacing: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    options.mode(if is_replacing { 0o600 } else { 0o666 });
    options.open(path)
}

#[cfg(target_vendor = "apple")]
pub fn check_replaceable(path: &Path) -> io::Result<()> {
    const DELETE_OK: libc::c_int = 1 << 12;
    let path = CString::new(path.as_os_str().as_bytes())?;
    match check(unsafe { libc::access(path.as_ptr(), DELETE_OK) }) {
        Err(error) if matches!(error.raw_os_error(), Some(libc::EACCES | libc::EPERM)) => {
            Err(io::Error::other(
                "cannot be replaced: its access list, or that of its directory, forbids to delete it",
            ))
        }
        _ => Ok(()),
    }
}

#[cfg(not(target_vendor = "apple"))]
pub fn check_replaceable(_path: &Path) -> io::Result<()> {
    Ok(())
}

pub fn copy_metadata(from: &Path, to: &File) -> io::Result<()> {
    let source = open(from)?;
    let (old, new) = (source.metadata()?, to.metadata()?);
    let owner = (old.uid() != new.uid()).then_some(old.uid());
    let group = (old.gid() != new.gid()).then_some(old.gid());
    if owner.is_some() || group.is_some() {
        let failed = |error| {
            io::Error::other(format!(
                "its owner {}:{} cannot be kept: {error}",
                old.uid(),
                old.gid()
            ))
        };
        fchown(to, owner, group).map_err(failed)?;
    }
    let failed = |error| {
        io::Error::other(format!(
            "its access list or attributes cannot be kept: {error}"
        ))
    };
    copy_attributes(&source, to).map_err(failed)?;
    to.set_permissions(Permissions::from_mode(old.mode() & 0o7777))
}

#[cfg(target_vendor = "apple")]
fn copy_attributes(from: &File, to: &File) -> io::Result<()> {
    let what = libc::COPYFILE_ACL | libc::COPYFILE_XATTR;
    check(unsafe { libc::fcopyfile(from.as_raw_fd(), to.as_raw_fd(), std::ptr::null_mut(), what) })
}

#[cfg(not(target_vendor = "apple"))]
fn copy_attributes(from: &File, to: &File) -> io::Result<()> {
    let (from, to) = (from.as_raw_fd(), to.as_raw_fd());
    let is_unsupported =
        |error: &io::Error| matches!(error.raw_os_error(), Some(libc::ENOTSUP | libc::ENOSYS));
    let names = read_all(|buffer, length| unsafe { libc::flistxattr(from, buffer.cast(), length) });
    let names = match names {
        Ok(names) => names,
        Err(error) if is_unsupported(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let c_name = CString::new(name)?;
        let value = read_all(|buffer, length| unsafe {
            libc::fgetxattr(from, c_name.as_ptr(), buffer.cast(), length)
        });
        let value = match value {
            Ok(value) => value,
            Err(error) if error.raw_os_error() == Some(libc::ENODATA) => continue,
            Err(error) => return Err(error),
        };
        let result = check(unsafe {
            libc::fsetxattr(to, c_name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
        });
        let is_of_system = name.starts_with(b"security.") || name.starts_with(b"trusted.");
        if !is_of_system {
            result?;
        }
    }
    Ok(())
}

#[cfg(not(target_vendor = "apple"))]
fn read_all(call: impl Fn(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
    loop {
        let length = call(std::ptr::null_mut(), 0);
        if length < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0; length as usize];
        if buffer.is_empty() {
            return Ok(buffer);
        }
        let length = call(buffer.as_mut_ptr(), buffer.len());
        if length >= 0 {
            buffer.truncate(length as usize);
            return Ok(buffer);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ERANGE) {
            return Err(error);
        }
    }
}

#[cfg(target_vendor = "apple")]
pub fn sync(file: &File) -> io::Result<()> {
    let result = check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) });
    result.or_else(|_| check(unsafe { libc::fsync(file.as_raw_fd()) }))
}

#[cfg(not(target_vendor = "apple"))]
pub fn sync(file: &File) -> io::Result<()> {
    file.sync_data()
}

pub fn back_up(path: &Path, backup: &Path) -> io::Result<bool> {
    if fs::hard_link(path, backup).is_ok() {
        return Ok(true);
    }
    let bytes = fs::read(path)?;
    let mut file = create(backup, true)?;
    let result = io::Write::write_all(&mut file, &bytes)
        .and_then(|()| copy_metadata(path, &file))
        .and_then(|()| sync(&file));
    if let Err(error) = result {
        let _ = fs::remove_file(backup);
        return Err(error);
    }
    Ok(true)
}

pub fn replace(path: &Path, new: &Path, _backup: Option<&Path>) -> io::Result<()> {
    fs::rename(new, path)
}

pub fn move_away(path: &Path, to: &Path) -> io::Result<()> {
    fs::rename(path, to)
}

pub fn place_new(new: &Path, path: &Path) -> io::Result<()> {
    match fs::hard_link(new, path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
        Err(_) if fs::symlink_metadata(path).is_err() => fs::rename(new, path),
        Err(error) => Err(error),
    }
}

pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

pub struct Signals {
    before: libc::sigset_t,
}

const HELD: [libc::c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

impl Signals {
    pub fn hold() -> Self {
        let mut set = MaybeUninit::uninit();
        let mut before = MaybeUninit::uninit();
        unsafe {
            libc::sigemptyset(set.as_mut_ptr());
            for signal in HELD {
                libc::sigaddset(set.as_mut_ptr(), signal);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, set.as_ptr(), before.as_mut_ptr());
            Self {
                before: before.assume_init(),
            }
        }
    }

    pub fn is_pending(&self) -> bool {
        let mut set = MaybeUninit::uninit();
        unsafe {
            libc::sigpending(set.as_mut_ptr()) == 0
                && HELD.iter().any(|signal| {
                    libc::sigismember(set.as_ptr(), *signal) == 1
                        && libc::sigismember(&self.before, *signal) == 0
                })
        }
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.before, std::ptr::null_mut());
        }
    }
}
