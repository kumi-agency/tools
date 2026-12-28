use std::ffi::OsString;
use std::path::Path;

use crate::files;
use crate::model::{Error, ErrorCode};
use crate::request::Caller;

const MAX_ID: usize = 100;

pub fn caller(given: Option<&str>, dir: &Path) -> Result<Caller, Error> {
    Ok(Caller {
        client: client()?,
        host: files::host_name(),
        session: session(given, |name| std::env::var_os(name), dir)?,
    })
}

fn client() -> Result<String, Error> {
    let state = files::state()?;
    let path = state.join("client.json");
    if let Some(id) = files::load(&path)? {
        return Ok(id);
    }
    let _lock = files::lock(&state.join("client.lock"), true)?;
    if let Some(id) = files::load(&path)? {
        return Ok(id);
    }
    let id = files::random();
    files::save(&path, &id)?;
    Ok(id)
}

type Named = (String, &'static str);

fn from(env: &impl Fn(&str) -> Option<OsString>, name: &'static str) -> Option<Named> {
    let id = env(name).filter(|id| !id.is_empty())?;
    Some((id.to_string_lossy().into_owned(), name))
}

fn checked((id, source): Named) -> Result<Named, Error> {
    match is_valid(&id) {
        true => Ok((id, source)),
        false => Err(Error::usage(format!(
            "invalid value '{id}' for {source}: only letters, digits, '.', '_' and '-' can be \
             used, and at most {MAX_ID} of them"
        ))),
    }
}

pub fn own(
    given: Option<&str>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<Option<Named>, Error> {
    let given = given.map(|id| (id.to_owned(), "--session"));
    let own = given.or_else(|| from(&env, "ARC_SESSION"));
    own.map(checked).transpose()
}

fn session(
    given: Option<&str>,
    env: impl Fn(&str) -> Option<OsString>,
    dir: &Path,
) -> Result<String, Error> {
    if let Some((id, _)) = own(given, &env)? {
        return Ok(id);
    }
    if let Some(named) = from(&env, "ASH_SESSION") {
        return Ok(checked(named)?.0);
    }
    if let Some((host, _)) = from(&env, "CLAUDE_CODE_SESSION_ID") {
        let id = format!("claude-{host}");
        return Ok(match is_valid(&id) {
            true => id,
            false => format!("claude-{:016x}", hash(host.as_bytes())),
        });
    }
    if dir.as_os_str().is_empty() {
        let message = "the current directory is gone";
        return Err(Error::new(ErrorCode::Directory, message));
    }
    let is_top = |dir: &&Path| dir.join(".git").exists();
    let top = dir.ancestors().find(is_top).unwrap_or(dir);
    let name = top.file_name().unwrap_or_default().to_string_lossy();
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let name = name.chars().take(40);
    let name: String = name.map(|c| if is_allowed(c) { c } else { '_' }).collect();
    let hash = hash(top.as_os_str().as_encoded_bytes()) as u32;
    Ok(format!("{name}-{hash:08x}"))
}

fn is_valid(id: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    !id.is_empty() && id.chars().all(is_allowed) && id.len() <= MAX_ID
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_comes_from_the_most_exact_source() {
        let of = |given: Option<&str>, vars: &[(&str, &str)]| {
            let env = |name: &str| {
                let found = vars.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| value.into())
            };
            session(given, env, Path::new("/x/my repo"))
        };
        let host = ("CLAUDE_CODE_SESSION_ID", "0b1c-22");
        let ash = ("ASH_SESSION", "of-ash");
        let own = ("ARC_SESSION", "own");
        assert_eq!(of(Some("given"), &[host, ash, own]).unwrap(), "given");
        assert_eq!(of(None, &[host, ash, own]).unwrap(), "own");
        assert_eq!(of(None, &[host, ash]).unwrap(), "of-ash");
        assert_eq!(of(None, &[host]).unwrap(), "claude-0b1c-22");
        assert!(of(None, &[]).unwrap().starts_with("my_repo-"));
        assert!(of(Some("a b"), &[]).is_err());
        assert!(of(None, &[("ARC_SESSION", "../x")]).is_err());
    }
}
