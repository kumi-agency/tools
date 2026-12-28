use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::{Error, ErrorCode, UPDATE};

pub const FORMAT: u32 = 1;

pub const RUNNERS: &str = ".local/share/arc/runners";
const STATE: &str = ".local/state/arc";
const MACHINES: &str = "machines";
const CONFIG: &str = ".config/arc";

const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

pub fn home() -> Result<PathBuf, Error> {
    let home = env::var_os(HOME).map(PathBuf::from);
    let home = home.filter(|home| home.is_absolute());
    home.ok_or_else(|| {
        let message = format!("{HOME} is not set, so there is no place for the files of arc");
        Error::io(message)
    })
}

pub fn state() -> Result<PathBuf, Error> {
    let all = private_below(&home()?, STATE)?;
    match machine() {
        Some(machine) => state_of(all, &machine),
        None => Ok(all),
    }
}

fn state_of(all: PathBuf, machine: &str) -> Result<PathBuf, Error> {
    let first = all.join("machine");
    match load::<String>(&first)? {
        Some(first) if first != machine => {
            let folder = all.join(MACHINES).join(machine);
            private_folder(&all.join(MACHINES))?;
            private_folder(&folder)?;
            Ok(folder)
        }
        Some(_) => Ok(all),
        None => {
            save(&first, &machine)?;
            Ok(all)
        }
    }
}

pub fn is_shared() -> bool {
    home().is_ok_and(|home| home.join(STATE).join(MACHINES).exists())
}

fn machine() -> Option<String> {
    let id = fs::read("/etc/machine-id").ok()?;
    let id = id.trim_ascii();
    (id.len() == 32).then(|| blake3::hash(id).to_hex()[..16].to_owned())
}

pub fn config() -> Result<PathBuf, Error> {
    private_below(&home()?, CONFIG)
}

fn private_below(home: &Path, rest: &str) -> Result<PathBuf, Error> {
    let folder = home.join(rest);
    let made = folder.parent().map_or(Ok(()), fs::create_dir_all);
    made.map_err(|error| cannot_use(&folder, &error))?;
    private_folder(&folder)?;
    Ok(folder)
}

pub fn cannot_use(path: &Path, error: &io::Error) -> Error {
    Error::io(format!("cannot use {}: {error}", path.display()))
}

#[cfg(unix)]
pub fn user() -> u32 {
    unsafe { libc::geteuid() }
}

pub fn private_folder(path: &Path) -> Result<(), Error> {
    let create = || -> io::Result<()> {
        #[cfg(unix)]
        let created =
            std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(path);
        #[cfg(windows)]
        let created = fs::create_dir(path);
        match created {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        let metadata = path.symlink_metadata()?;
        if !metadata.is_dir() {
            return Err(io::Error::other("it is not a directory"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};

            if metadata.uid() != user() {
                return Err(io::Error::other("it belongs to another user"));
            }
            if metadata.mode() & 0o077 != 0 {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    };
    create().map_err(|error| cannot_use(path, &error))
}

#[cfg(unix)]
pub fn keep_private(file: &Path) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let metadata = file.metadata()?;
    if metadata.uid() != user() {
        return Err(io::Error::other("it belongs to another user"));
    }
    match metadata.mode() & 0o077 {
        0 => Ok(()),
        _ => fs::set_permissions(file, fs::Permissions::from_mode(0o600)),
    }
}

#[cfg(windows)]
pub fn keep_private(_file: &Path) -> io::Result<()> {
    Ok(())
}

pub fn unique() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{count}", random())
}

pub fn random() -> String {
    let mut bytes = [0; 16];
    fill(&mut bytes).expect("every system that arc runs on has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(unix)]
fn fill(bytes: &mut [u8]) -> io::Result<()> {
    io::Read::read_exact(&mut File::open("/dev/urandom")?, bytes)
}
#[cfg(windows)]
use crate::windows::fill;

fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.{}", unique()));
    let write = || {
        let mut file = private().create_new(true).open(&temporary)?;
        file.write_all(content)?;
        drop(file);
        rename(&temporary, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

#[cfg(unix)]
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}
#[cfg(windows)]
pub use crate::windows::rename;

pub fn save(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    let content = serde_json::to_vec(value).map_err(io::Error::from);
    let saved = content.and_then(|content| replace(path, &content));
    saved.map_err(|error| cannot_use(path, &error))
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(cannot_use(path, &error)),
    };
    let value = serde_json::from_slice(&content);
    let value = value.map_err(|error| cannot_use(path, &io::Error::from(error)))?;
    Ok(Some(value))
}

pub fn load_known<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, Error> {
    #[derive(serde::Deserialize)]
    struct Part {
        schema: u32,
    }
    if let Ok(Some(part)) = load::<Part>(path)
        && part.schema > FORMAT
    {
        let message = format!(
            "only a newer version of arc can read {}{UPDATE}",
            path.display()
        );
        return Err(Error::new(ErrorCode::State, message));
    }
    load(path)
}

pub fn lock(path: &Path, waits: bool) -> Result<Option<File>, Error> {
    let file = private().create(true).truncate(false).open(path);
    let file = file.map_err(|error| cannot_use(path, &error))?;
    if waits {
        file.lock().map_err(|error| cannot_use(path, &error))?;
        return Ok(Some(file));
    }
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => Err(cannot_use(path, &error)),
    }
}

pub fn age(path: &Path) -> Option<Duration> {
    let modified = path.symlink_metadata().ok()?.modified().ok()?;
    SystemTime::now().duration_since(modified).ok()
}

pub fn expand(given: &Path, home: &Path, base: &Path) -> PathBuf {
    match given.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home.to_owned(),
        Ok(rest) => home.join(rest),
        Err(_) if given.as_os_str().is_empty() => base.to_owned(),
        Err(_) => base.join(given),
    }
}

pub fn program() -> io::Result<PathBuf> {
    let path = env::current_exe()?;
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let name = path.as_os_str().as_bytes();
        if let Some(name) = name.strip_suffix(b" (deleted)") {
            return Ok(OsStr::from_bytes(name).into());
        }
    }
    Ok(path)
}

pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    let path = path.canonicalize()?;
    #[cfg(windows)]
    let path = crate::windows::plain(path);
    Ok(path)
}

#[cfg(unix)]
pub struct Account {
    pub name: String,
    pub shell: PathBuf,
}

#[cfg(unix)]
pub fn account() -> Option<Account> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::ptr;

    let mut buffer = vec![0; 16 << 10];
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut found = ptr::null_mut();
        let size = buffer.len();
        libc::getpwuid_r(user(), &mut entry, buffer.as_mut_ptr(), size, &mut found);
        if found.is_null() {
            return None;
        }
        let shell = CStr::from_ptr(entry.pw_shell).to_bytes();
        Some(Account {
            name: CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned(),
            shell: OsStr::from_bytes(shell).into(),
        })
    }
}

#[cfg(unix)]
pub fn host_name() -> String {
    use std::ffi::CStr;

    let mut buffer = [0_u8; 256];
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) };
    let name = CStr::from_bytes_until_nul(&buffer).unwrap_or_default();
    match result {
        0 => name.to_string_lossy().into_owned(),
        _ => "unknown".to_owned(),
    }
}

#[cfg(windows)]
pub fn host_name() -> String {
    env::var("COMPUTERNAME").map_or_else(|_| "unknown".to_owned(), |name| name.to_lowercase())
}

pub fn missing_directory(path: &Path, given: &str) -> Error {
    let problem = match path.metadata() {
        Ok(metadata) if !metadata.is_dir() => format!("not a directory: {given}"),
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            format!("cannot use the directory {given}: {error}")
        }
        _ => format!("no such directory: {given}"),
    };
    Error::new(ErrorCode::Directory, problem)
}

#[cfg(test)]
#[track_caller]
pub fn check_format<T: Serialize + DeserializeOwned>(old: &str) -> T {
    let read: T = serde_json::from_str(old).unwrap();
    let value: serde_json::Value = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), value);
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn paths_count_from_the_right_place() {
        let expand = |given: &str| expand(given.as_ref(), "/home/a".as_ref(), "/w".as_ref());
        for (given, expected) in [
            ("~", "/home/a"),
            ("~/x", "/home/a/x"),
            ("x/y", "/w/x/y"),
            ("", "/w"),
            ("/x", "/x"),
            ("~b/x", "/w/~b/x"),
        ] {
            assert_eq!(expand(given), Path::new(expected), "{given}");
        }
    }

    #[test]
    fn machines_with_one_home_do_not_mix() {
        let all = env::temp_dir().join(format!("arc-files-{}", unique()));
        fs::create_dir(&all).unwrap();
        let of = |machine: &str| state_of(all.clone(), machine).unwrap();
        assert_eq!(of("a"), all);
        assert_eq!(of("b"), all.join("machines/b"));
        assert_eq!(of("a"), all);
        assert_eq!(of("b"), all.join("machines/b"));
        fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn what_is_newer_is_not_guessed() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Known {
            name: String,
        }
        let file = env::temp_dir().join(format!("arc-files-{}", unique()));
        let of = |text: &str| {
            fs::write(&file, text).unwrap();
            load_known::<Known>(&file)
        };
        let name = "a".to_owned();
        let known = of(r#"{"schema":1,"name":"a","more":[1]}"#).unwrap();
        assert_eq!(known, Some(Known { name }));
        for text in [r#"{"schema":2,"name":"a"}"#, r#"{"schema":2,"name":{}}"#] {
            let error = of(text).unwrap_err();
            assert_eq!(error.code, ErrorCode::State);
            assert!(error.message.contains("newer version"), "{error}");
        }
        assert_eq!(of("{").unwrap_err().code, ErrorCode::Io);
        fs::remove_file(&file).unwrap();
        assert_eq!(load_known::<Known>(&file).unwrap(), None);
    }

    #[cfg(windows)]
    #[test]
    fn paths_count_from_the_right_place() {
        let (home, base) = (r"C:\Users\a", r"D:\w");
        let expand = |given: &str| expand(given.as_ref(), home.as_ref(), base.as_ref());
        for (given, expected) in [
            ("~", r"C:\Users\a"),
            ("~/x", r"C:\Users\a\x"),
            (r"~\x\y", r"C:\Users\a\x\y"),
            ("x/y", r"D:\w\x\y"),
            ("", r"D:\w"),
            (r"\x", r"D:\x"),
            ("C:/x", r"C:\x"),
            (r"\\server\share\x", r"\\server\share\x"),
        ] {
            assert_eq!(expand(given), Path::new(expected), "{given}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_others_can_read_becomes_private() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let file = env::temp_dir().join(format!("arc-files-{}", unique()));
        fs::write(&file, "x").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        keep_private(&file).unwrap();
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        fs::remove_file(&file).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_others_is_not_private() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let folder = env::temp_dir().join(format!("arc-files-{}", unique()));
        fs::create_dir(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        private_folder(&folder).unwrap();
        assert_eq!(folder.metadata().unwrap().mode() & 0o777, 0o700);
        let file = folder.join("x");
        replace(&file, b"1").unwrap();
        replace(&file, b"2").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"2");
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert!(private_folder(&file).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
