use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ash::text::Text;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::model::Error;

pub const COMMAND: &str = "__environment";
const FILE: &str = "environment.json";
const LIMIT: Duration = Duration::from_secs(10);
const FIRST_LIMIT: Duration = Duration::from_secs(6);

const OWN: [&str; 13] = [
    "_",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "SSH_CLIENT",
    "SSH_CONNECTION",
    "SSH_TTY",
    "XDG_SESSION_ID",
    "XDG_SESSION_TYPE",
    "XDG_SESSION_CLASS",
    "INVOCATION_ID",
    "SYSTEMD_EXEC_PID",
    ash::process::MARK,
];
const OF_CONNECTION: [&str; 3] = [
    "SSH_AUTH_SOCK",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
];

type Variables = Vec<(Text, Text)>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub variables: Variables,
    pub problem: Option<String>,
}

fn path() -> Result<PathBuf, Error> {
    Ok(files::state()?.join(FILE))
}

pub fn known() -> Result<Environment, Error> {
    match files::load(&path()?) {
        Ok(Some(environment)) => Ok(environment),
        Ok(None) | Err(_) => refresh(),
    }
}

pub fn refresh() -> Result<Environment, Error> {
    let path = path()?;
    let environment = read();
    match environment.problem {
        None => files::save(&path, &environment)?,
        Some(_) => drop(fs::remove_file(&path)),
    }
    Ok(environment)
}

fn read() -> Environment {
    let shell = env::var_os("SHELL").map(PathBuf::from);
    let shell = shell.filter(|shell| shell.is_file());
    let shell = shell.or_else(|| files::account().map(|account| account.shell));
    let shell = shell.unwrap_or_else(|| "/bin/sh".into());
    let start = Instant::now();
    let tries = [
        (&["-l", "-i", "-c"][..], FIRST_LIMIT),
        (&["-l", "-c"][..], LIMIT),
        (&["-c"][..], LIMIT),
    ];
    let mut problem = String::new();
    for (options, limit) in tries {
        match ask(&shell, options, start + limit) {
            Ok(variables) => {
                let variables = variables.into_iter().filter(|(name, _)| is_shared(name));
                return Environment {
                    variables: variables.collect(),
                    problem: None,
                };
            }
            Err(error) => problem = error.to_string(),
        }
    }
    Environment {
        variables: own(),
        problem: Some(format!(
            "the variables of the login shell are not known, so commands may not find every \
             program: {} {problem}",
            shell.display()
        )),
    }
}

fn is_shared(name: &Text) -> bool {
    !OWN.iter().any(|own| name.as_os_str() == *own)
}

fn own() -> Variables {
    env::vars_os()
        .map(|(name, value)| (Text(name), Text(value)))
        .collect()
}

fn ask(shell: &Path, options: &[&str], until: Instant) -> io::Result<Variables> {
    let file = files::state().map_err(io::Error::other)?;
    let file = file.join(format!("environment-{}", files::unique()));
    let program = files::program()?;
    let line = [program.as_os_str(), OsStr::new(COMMAND), file.as_os_str()];
    let mut command = Command::new(shell);
    command
        .args(options)
        .arg(ash::text::command_line(&line))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = command.spawn()?;
    let result = loop {
        if let Ok(Some(variables)) = files::load(&file) {
            break Ok(variables);
        }
        if let Some(status) = child.try_wait()? {
            let found = files::load(&file).ok().flatten();
            break found.ok_or_else(|| io::Error::other(format!("has ended with {status}")));
        }
        if Instant::now() >= until {
            break Err(io::Error::other("did not get ready in time"));
        }
        thread::sleep(Duration::from_millis(5));
    };
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.wait();
    let _ = fs::remove_file(&file);
    result
}

pub fn main(file: Option<OsString>) -> io::Result<()> {
    let file = file.ok_or_else(|| io::Error::other("there is no file to write to"))?;
    files::replace(Path::new(&file), &serde_json::to_vec(&own())?)
}

impl Environment {
    pub unsafe fn apply(&self) {
        let own: Vec<(OsString, OsString)> = env::vars_os().collect();
        for (name, _) in &own {
            unsafe { env::remove_var(name) };
        }
        let of_connection = |name: &OsStr| OF_CONNECTION.iter().any(|own| name == *own);
        let own = own.iter().filter(|(name, _)| of_connection(name));
        let kept = self.variables.iter();
        let kept = kept.filter(|(name, _)| name.as_os_str() != "SSH_AUTH_SOCK");
        let kept = kept.map(|(name, value)| (&name.0, &value.0));
        for (name, value) in kept.chain(own.map(|(name, value)| (name, value))) {
            unsafe { env::set_var(name, value) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_of_the_first_version_are_known() {
        let known: Environment =
            files::check_format(include_str!("../tests/formats/early/environment.json"));
        assert_eq!(known.variables.len(), 2);
    }
}
