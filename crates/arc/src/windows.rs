use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;
use std::thread;
use std::time::Duration;

use crate::model::{Error, ErrorCode, printable_name};
use ash::text::Text;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_PRIVILEGE_NOT_HELD, ERROR_SHARING_VIOLATION,
    HANDLE,
};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};
use windows_sys::Win32::Security::TOKEN_DUPLICATE;
use windows_sys::Win32::Security::TOKEN_QUERY;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_DATA, FileBasicInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx,
};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    handle.as_raw_handle()
}

pub fn check(result: i32) -> io::Result<()> {
    match result {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
    let (to, length) = (bytes.as_mut_ptr(), bytes.len() as u32);
    match unsafe { BCryptGenRandom(null_mut(), to, length, BCRYPT_USE_SYSTEM_PREFERRED_RNG) } {
        0.. => Ok(()),
        status => Err(io::Error::other(format!("no random numbers: {status:#x}"))),
    }
}

pub fn plain(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return path;
    };
    let start = match prefix.kind() {
        Prefix::VerbatimDisk(disk) => format!("{}:", char::from(disk)).into(),
        Prefix::VerbatimUNC(server, share) => {
            let mut start = OsString::from(r"\\");
            start.push(server);
            start.push(r"\");
            start.push(share);
            start
        }
        _ => return path,
    };
    let is_usual = |part: Component| match part {
        Component::Normal(name) => problem_of(name).is_none(),
        _ => true,
    };
    let mut plain = PathBuf::from(start);
    plain.push(parts.as_path());
    match parts.all(is_usual) && plain.as_os_str().encode_wide().count() < 260 {
        true => plain,
        false => path,
    }
}

pub fn without_prefix(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_owned();
    };
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(rest), _) => format!(r"\\{rest}").into(),
        (_, Some(rest)) => rest.into(),
        _ => path.to_owned(),
    }
}

pub fn portable(path: &Path) -> Text {
    match path.to_str() {
        Some(path) => path.replace('\\', "/").into(),
        None => path.as_os_str().into(),
    }
}

pub fn problem_of(name: &OsStr) -> Option<&'static str> {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

    let Some(name) = name.to_str() else {
        return Some("is no text");
    };
    if name.contains(|c: char| c < ' ' || r#"<>:"/\|?*"#.contains(c)) {
        return Some(r#"has one of < > : " / \ | ? * or a control character"#);
    }
    if name.ends_with(['.', ' ']) {
        return Some("ends with a dot or a space");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_uppercase();
    let is_port = |stem: &str| {
        let number = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
        let mut number = number.unwrap_or_default().chars();
        matches!(number.next(), Some('0'..='9' | '¹' | '²' | '³')) && number.next().is_none()
    };
    (DEVICES.contains(&&*stem) || is_port(&stem)).then_some("is the name of a device")
}

pub fn check_name(name: &OsStr) -> Result<(), Error> {
    let Some(problem) = problem_of(name) else {
        return Ok(());
    };
    let name = printable_name(&name.to_string_lossy());
    let message = format!("Windows cannot have anything with the name '{name}', which {problem}");
    Err(Error::new(ErrorCode::Path, message))
}

const TRIES: u32 = 20;
const PAUSE: Duration = Duration::from_millis(50);

fn is_in_use(error: &io::Error) -> bool {
    let codes = [
        ERROR_SHARING_VIOLATION,
        ERROR_LOCK_VIOLATION,
        ERROR_ACCESS_DENIED,
    ];
    let is_it = |code: &u32| error.raw_os_error() == Some(*code as i32);
    codes.iter().any(is_it)
}

fn patiently<T>(act: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..TRIES {
        match act() {
            Err(error) if is_in_use(&error) => thread::sleep(PAUSE),
            result => return result,
        }
    }
    act()
}

pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

pub fn remove_file(path: &Path) -> io::Result<()> {
    patiently(|| match fs::remove_file(path) {
        Err(_) if path.symlink_metadata().is_ok_and(|it| it.is_symlink()) => {
            fs::remove_dir(path).or_else(|_| fs::remove_file(path))
        }
        result => result,
    })
}

fn check_free(path: &Path) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.access_mode(FILE_WRITE_DATA | DELETE);
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    match options.open(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn keep_busy<T: Copy>(files: &mut Vec<T>, whole: impl Fn(T) -> PathBuf) {
    for index in 0..TRIES {
        let mut can_wait = false;
        files.retain(|file| match check_free(&whole(*file)) {
            Ok(()) => false,
            Err(error) => {
                let is_locked = whole(*file)
                    .symlink_metadata()
                    .is_ok_and(|now| now.permissions().readonly());
                can_wait |= is_in_use(&error) && !is_locked;
                true
            }
        });
        if !can_wait || index + 1 == TRIES {
            return;
        }
        thread::sleep(PAUSE);
    }
}

fn open_to_ask(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.access_mode(FILE_READ_ATTRIBUTES);
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    options.open(path)
}

pub fn change_of(path: &Path) -> io::Result<(u64, u64)> {
    let file = open_to_ask(path)?;
    unsafe {
        let mut basic: FILE_BASIC_INFO = std::mem::zeroed();
        let size = size_of_val(&basic) as u32;
        let to = (&raw mut basic).cast();
        check(GetFileInformationByHandleEx(
            raw(&file),
            FileBasicInfo,
            to,
            size,
        ))?;
        let mut whole: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        check(GetFileInformationByHandle(raw(&file), &mut whole))?;
        let number = u64::from(whole.nFileIndexHigh) << 32 | u64::from(whole.nFileIndexLow);
        Ok((basic.ChangeTime as u64, number))
    }
}

pub fn since_1970(time: u64) -> (i64, i64) {
    const STEPS: u64 = 10_000_000;
    const UNTIL_1970: i64 = 11_644_473_600;
    (
        (time / STEPS) as i64 - UNTIL_1970,
        (time % STEPS) as i64 * 100,
    )
}

pub fn symlink(target: &Path, is_directory: bool, link: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let target: PathBuf = target.components().collect();
    let made = match is_directory {
        true => symlink_dir(target, link),
        false => symlink_file(target, link),
    };
    made.map_err(|error| match error.raw_os_error() {
        Some(code) if code == ERROR_PRIVILEGE_NOT_HELD as i32 => io::Error::other(
            "this user may not create symbolic links; an administrator can allow that with the \
             developer mode of Windows, or leave them out: --exclude PATTERN",
        ),
        _ => error,
    })
}

pub fn program_of_script(mut words: Vec<OsString>) -> Vec<OsString> {
    let Some(name) = words.first().and_then(|name| name.to_str()) else {
        return words;
    };
    let name = name.trim_end_matches(".exe").to_owned();
    let start = match &*name {
        "python3" | "python" => python(),
        "sh" | "bash" => shell(&name),
        _ => return words,
    };
    words.splice(..1, start.unwrap_or_else(|| vec![name.into()]));
    words
}

fn on_path(program: &str) -> impl Iterator<Item = PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = env::split_paths(&path).collect();
    let name = format!("{program}.exe");
    let places = folders.into_iter().map(move |folder| folder.join(&name));
    places.filter(|place| place.symlink_metadata().is_ok())
}

fn python() -> Option<Vec<OsString>> {
    let is_from_shop = |place: &PathBuf| {
        let mut parts = place.iter();
        parts.any(|part| part.eq_ignore_ascii_case("WindowsApps"))
    };
    let all = || on_path("python3").chain(on_path("python"));
    if let Some(place) = all().find(|place| !is_from_shop(place)) {
        return Some(vec![place.into()]);
    }
    if let Some(place) = on_path("py").next() {
        return Some(vec![place.into(), "-3".into()]);
    }
    all().next().map(|place| vec![place.into()])
}

fn shell(name: &str) -> Option<Vec<OsString>> {
    let is_linux = |place: &PathBuf| {
        let mut parts = place.iter();
        parts.any(|part| {
            part.eq_ignore_ascii_case("System32") || part.eq_ignore_ascii_case("WindowsApps")
        })
    };
    let of_git = on_path("git").filter_map(|git| Some(git.parent()?.parent()?.to_owned()));
    let usual = env::var_os("ProgramFiles").map(|folder| PathBuf::from(folder).join("Git"));
    let of_git = of_git
        .chain(usual)
        .map(|git| git.join("bin").join(format!("{name}.exe")));
    let mut all = on_path(name).filter(|place| !is_linux(place)).chain(of_git);
    all.find(|place| place.is_file())
        .map(|place| vec![place.into()])
}

pub fn variables() -> io::Result<Vec<(Text, Text)>> {
    use std::os::windows::ffi::OsStringExt;

    let mut found = Vec::new();
    unsafe {
        let mut token = null_mut();
        let access = TOKEN_QUERY | TOKEN_DUPLICATE;
        check(OpenProcessToken(GetCurrentProcess(), access, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut block = null_mut();
        check(CreateEnvironmentBlock(&mut block, raw(&token), 0))?;
        let mut next = block.cast::<u16>().cast_const();
        while *next != 0 {
            let length = (0..).find(|index| *next.add(*index) == 0).unwrap_or(0);
            let text = std::slice::from_raw_parts(next, length);
            next = next.add(length + 1);
            let equals = text.iter().position(|unit| *unit == u16::from(b'='));
            if let Some(equals @ 1..) = equals {
                let (name, value) = (&text[..equals], &text[equals + 1..]);
                let text = |units| Text(OsString::from_wide(units));
                found.push((text(name), text(value)));
            }
        }
        DestroyEnvironmentBlock(block);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_windows_takes_for_something_else_are_known() {
        for name in [
            "a",
            "con-text",
            "console.rs",
            "com",
            "com10",
            "COM",
            "nul_",
            ".a",
            "a b",
            "漢",
            "lpt",
        ] {
            assert_eq!(problem_of(name.as_ref()), None, "{name}");
        }
        for name in [
            "con", "NUL", "aux.rs", "Com1.txt", "lpt¹", "nul .x", "a:b", "a.", "a ", "a?", "a\\b",
            "a\u{1}", "CONIN$",
        ] {
            assert!(problem_of(name.as_ref()).is_some(), "{name}");
        }
    }

    #[test]
    fn a_path_is_the_one_that_people_know() {
        let plain = |path: &str| plain(path.into()).to_str().unwrap().to_owned();
        assert_eq!(plain(r"\\?\C:\a\b"), r"C:\a\b");
        assert_eq!(plain(r"\\?\C:\"), r"C:\");
        assert_eq!(plain(r"\\?\UNC\server\share\a"), r"\\server\share\a");
        assert_eq!(plain(r"C:\a"), r"C:\a");
        assert_eq!(plain(r"\\?\C:\a\nul"), r"\\?\C:\a\nul");
        let long = format!(r"\\?\C:\{}", r"abcdefghi\".repeat(30));
        assert_eq!(plain(&long), long);
    }

    #[test]
    fn times_are_those_of_unix() {
        assert_eq!(since_1970(116_444_736_000_000_000), (0, 0));
        assert_eq!(since_1970(116_444_736_010_000_001), (1, 100));
    }

    #[test]
    fn a_file_in_use_is_noticed() {
        use std::os::windows::fs::OpenOptionsExt;

        let folder = std::env::temp_dir().join(format!("arc-windows-{}", crate::files::unique()));
        fs::create_dir(&folder).unwrap();
        let file = folder.join("a");
        fs::write(&file, "x").unwrap();
        assert!(check_free(&file).is_ok());
        assert!(check_free(&folder.join("none")).is_ok());
        let open = OpenOptions::new().read(true).share_mode(0).open(&file);
        assert!(check_free(&file).is_err());
        drop(open);
        assert!(check_free(&file).is_ok());
        assert!(check_free(&std::env::current_exe().unwrap()).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_variables_have_a_path() {
        let found = variables().unwrap();
        let is_path = |name: &Text| name.shown().eq_ignore_ascii_case("path");
        assert!(
            found
                .iter()
                .any(|(name, value)| is_path(name) && !value.0.is_empty())
        );
    }
}
