use std::env;
use std::ffi::{OsStr, OsString};
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;

use ash::text::Text;
use serde::{Deserialize, Serialize};

#[cfg(any(unix, test))]
use crate::files;
use crate::model::Error;

#[cfg(unix)]
mod shell;
#[cfg(unix)]
use shell::read;
#[cfg(unix)]
pub use shell::{COMMAND, main};

#[cfg(unix)]
const FILE: &str = "environment.json";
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

#[cfg(unix)]
fn path() -> Result<PathBuf, Error> {
    Ok(files::state()?.join(FILE))
}

#[cfg(unix)]
pub fn known() -> Result<Environment, Error> {
    match files::load(&path()?) {
        Ok(Some(environment)) => Ok(environment),
        Ok(None) | Err(_) => refresh(),
    }
}

#[cfg(windows)]
pub fn known() -> Result<Environment, Error> {
    Ok(read())
}
#[cfg(windows)]
pub use self::known as refresh;

#[cfg(unix)]
pub fn refresh() -> Result<Environment, Error> {
    let path = path()?;
    let environment = read();
    match environment.problem {
        None => files::save(&path, &environment)?,
        Some(_) => drop(fs::remove_file(&path)),
    }
    Ok(environment)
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

fn own() -> Variables {
    env::vars_os()
        .map(|(name, value)| (Text(name), Text(value)))
        .collect()
}

#[cfg(windows)]
fn read() -> Environment {
    let is_test = cfg!(debug_assertions) && env::var_os("ARC_TEST_VARIABLES").is_some();
    if is_test {
        return Environment {
            variables: own(),
            problem: None,
        };
    }
    match crate::windows::variables() {
        Ok(variables) => Environment {
            variables,
            problem: None,
        },
        Err(error) => Environment {
            variables: own(),
            problem: Some(format!(
                "the variables of the user are not known, so commands may not find every program: \
                 {error}"
            )),
        },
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
