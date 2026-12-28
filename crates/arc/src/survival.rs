#[cfg(unix)]
use std::env;
use std::io;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{fs, thread};

use ash::process::{Identity, detach_from_terminal, is_running, kill};
#[cfg(unix)]
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::{Error, ErrorCode};
use crate::request::Looked;

pub const COMMAND: &str = "__stay";
const STAY: Duration = Duration::from_secs(60);
#[cfg(unix)]
const FILE: &str = "machine.json";

#[cfg(unix)]
#[derive(Debug, Default, Serialize, Deserialize)]
struct Known {
    #[serde(default)]
    needs_scope: bool,
}

#[cfg(unix)]
fn path() -> Result<PathBuf, Error> {
    Ok(files::state()?.join(FILE))
}

#[cfg(unix)]
fn known() -> Known {
    let known = path().and_then(|path| files::load(&path));
    known.ok().flatten().unwrap_or_default()
}

#[cfg(unix)]
pub fn use_scope(on: bool) -> Result<(), Error> {
    files::save(&path()?, &Known { needs_scope: on })
}

#[cfg(unix)]
pub fn enter_scope(args: &[&str]) {
    const ENTERED: &str = "ARC_SCOPE";

    if cfg!(not(target_os = "linux")) || env::var_os(ENTERED).is_some() || !known().needs_scope {
        return;
    }
    let Ok(program) = files::program() else {
        return;
    };
    let mut command = scoped(&program);
    let _ = std::os::unix::process::CommandExt::exec(command.args(args).env(ENTERED, "1"));
}

#[cfg(unix)]
fn scoped(program: &std::path::Path) -> Command {
    let mut command = Command::new("systemd-run");
    command.args(["--user", "--scope", "--quiet", "--collect", "--"]);
    command.arg(program);
    let folder = PathBuf::from(format!("/run/user/{}", files::user()));
    if folder.is_dir() {
        command.env("XDG_RUNTIME_DIR", folder);
        command.env_remove("DBUS_SESSION_BUS_ADDRESS");
    }
    command
}

pub fn leave(is_scoped: bool) -> Result<String, Error> {
    let failed = |problem: String| {
        let how = if is_scoped { " with systemd-run" } else { "" };
        let message = format!("cannot start a process{how}: {problem}");
        Error::new(ErrorCode::Survival, message)
    };
    let program = files::program().map_err(|error| failed(error.to_string()))?;
    #[cfg(unix)]
    let mut command = match is_scoped {
        true => scoped(&program),
        false => Command::new(&program),
    };
    #[cfg(windows)]
    let mut command = Command::new(&program);
    let mark = files::state()?.join(format!("stay-{}", files::unique()));
    command
        .arg(COMMAND)
        .arg(&mark)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    let child = command.spawn();
    #[cfg(windows)]
    let child = {
        ash::process::keep_streams_private();
        ash::process::spawn_apart(&mut command)
    };
    let mut child = child.map_err(|error| failed(error.to_string()))?;
    for _ in 0..1000 {
        if let Ok(Some(identity)) = files::load::<Identity>(&mark) {
            let _ = fs::remove_file(&mark);
            return Ok(serde_json::to_string(&identity).expect("it has two numbers"));
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    let _ = fs::remove_file(&mark);
    let output = child.wait_with_output();
    let said = output.map(|output| String::from_utf8_lossy(&output.stderr).trim().to_owned());
    Err(failed(said.unwrap_or_default()))
}

pub fn main(mark: Option<std::ffi::OsString>) -> io::Result<()> {
    let mark = mark.ok_or_else(|| io::Error::other("there is no file to write to"))?;
    detach_from_terminal();
    #[cfg(unix)]
    close_streams();
    files::replace(mark.as_ref(), &serde_json::to_vec(&Identity::own())?)?;
    thread::sleep(STAY);
    Ok(())
}

#[cfg(unix)]
fn close_streams() {
    let null = fs::File::open("/dev/null");
    if let Ok(null) = null {
        unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&null), 2) };
    }
}

pub fn look(process: &str) -> Result<Looked, Error> {
    let identity: Identity = serde_json::from_str(process)
        .map_err(|error| Error::new(ErrorCode::Protocol, error.to_string()))?;
    let is_alive = is_running(identity);
    if is_alive {
        kill(identity);
    }
    #[cfg(windows)]
    let (lingers, user) = (None, std::env::var("USERNAME").unwrap_or_default());
    #[cfg(unix)]
    let (lingers, user) = {
        let user = files::account().map(|account| account.name);
        let user = user.unwrap_or_else(|| files::user().to_string());
        let has_manager = PathBuf::from("/run/systemd/system").is_dir();
        let lingers = PathBuf::from("/var/lib/systemd/linger").join(&user);
        (has_manager.then(|| lingers.exists()), user)
    };
    Ok(Looked {
        is_alive,
        lingers,
        user,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn what_the_first_version_has_found_out_is_known() {
        let known: Known = files::check_format(include_str!("../tests/formats/early/machine.json"));
        assert!(known.needs_scope);
    }
}
