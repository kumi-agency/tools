use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::files::{self, RUNNERS};
use crate::model::{Error, ErrorCode, VERSION, printable};
use crate::transport::{End, Reuse, Ssh};

pub const INSTALL: &str = "__install";
const INSTALLED: &str = "arc: installed";
const RELEASES: &str = "https://github.com/kumi-agency/tools/releases/download";
const PATIENCE: Duration = Duration::from_secs(30);
const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const USED: &str = "used";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "aarch64-apple-darwin")]
    MacArm,
    #[serde(rename = "x86_64-unknown-linux-musl")]
    LinuxIntel,
    #[serde(rename = "aarch64-unknown-linux-musl")]
    LinuxArm,
}

impl Platform {
    fn of(system: &str, machine: &str) -> Option<Self> {
        match (system, machine) {
            ("Darwin", "arm64") => Some(Self::MacArm),
            ("Linux", "x86_64" | "amd64") => Some(Self::LinuxIntel),
            ("Linux", "aarch64" | "arm64") => Some(Self::LinuxArm),
            _ => None,
        }
    }

    pub fn own() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(Self::MacArm),
            ("linux", "x86_64") => Some(Self::LinuxIntel),
            ("linux", "aarch64") => Some(Self::LinuxArm),
            _ => None,
        }
    }

    pub fn target(self) -> &'static str {
        match self {
            Self::MacArm => "aarch64-apple-darwin",
            Self::LinuxIntel => "x86_64-unknown-linux-musl",
            Self::LinuxArm => "aarch64-unknown-linux-musl",
        }
    }

    pub fn tags(self) -> [&'static str; 2] {
        match self {
            Self::MacArm => ["macos", "aarch64"],
            Self::LinuxIntel => ["linux", "x86_64"],
            Self::LinuxArm => ["linux", "aarch64"],
        }
    }
}

fn version() -> String {
    let given = std::env::var("ARC_TEST_VERSION").ok();
    let given = given.filter(|_| cfg!(debug_assertions));
    given.unwrap_or_else(|| VERSION.to_owned())
}

pub fn runner_command(starts_jobs: bool) -> String {
    let jobs = if starts_jobs { " --jobs" } else { "" };
    format!("~/{RUNNERS}/{}/arc runner --stdio{jobs}", version())
}

pub fn detect(ssh: &Ssh) -> Result<Platform, Error> {
    const BEGIN: &str = "arc-system-begin";
    let command = format!("echo {BEGIN}; uname -s; uname -m; echo arc-system-end");
    let (end, out) = talk(ssh, &command, None)?;
    let answer = out.rsplit_once(BEGIN).map(|(_, answer)| answer);
    let mut lines = answer.unwrap_or_default().lines().map(str::trim).skip(1);
    let (system, machine) = (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    );
    if lines.next() != Some("arc-system-end") {
        let said = [&*end.said, out.trim()].join("\n");
        let said = ard::budget::elide_middle(said.trim(), 400).into_owned();
        let message = format!("the login shell there does not run commands: {said}");
        return Err(Error::new(ErrorCode::Platform, message));
    }
    Platform::of(system, machine).ok_or_else(|| {
        let message = format!(
            "arc does not run on {system} {machine}; it runs on Linux (x86_64, aarch64) and on \
             macOS (aarch64)"
        );
        Error::new(ErrorCode::Platform, message)
    })
}

fn talk(ssh: &Ssh, command: &str, input: Option<&[u8]>) -> Result<(End, String), Error> {
    let mut stream = ssh.start(command, Reuse::Fresh, input.is_some())?;
    let to = stream.to.take();
    let from = stream.from.take().expect("it is there");
    let (sender, answer) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let _ = from.take(1 << 20).read_to_end(&mut out);
        let _ = sender.send(out);
    });
    if let (Some(mut to), Some(input)) = (to, input) {
        let _ = to.write_all(input);
    }
    let out = answer.recv_timeout(PATIENCE);
    let end = stream
        .process
        .end(Duration::from_secs(u64::from(out.is_ok())));
    let out = out.unwrap_or_default();
    match stream.process.failure(&end) {
        Some(error) => Err(error),
        None => Ok((end, printable(&String::from_utf8_lossy(&out)))),
    }
}

pub fn install(ssh: &Ssh, platform: Platform, given: Option<&Path>) -> Result<(), Error> {
    let program = program(platform, given)?;
    let sum = blake3::hash(&program).to_hex();
    let version = version();
    let script = format!(
        "umask 077 && d=\"$HOME/{RUNNERS}/{version}\" && mkdir -p \"$d\" && t=\"$d/.new.$$\" && \
         cat >\"$t\" && chmod 700 \"$t\" && \"$t\" {INSTALL} {sum}; s=$?; rm -f \"$t\"; exit $s"
    );
    let (end, out) = talk(ssh, &format!("sh -c '{script}'"), Some(&program))?;
    if out.lines().any(|line| line.trim() == INSTALLED) {
        return Ok(());
    }
    let reason = match end.said.is_empty() {
        true => out.trim(),
        false => &end.said,
    };
    let reason = ard::budget::elide_middle(reason, 400);
    let message = format!("cannot install the runner in ~/{RUNNERS}: {reason}");
    Err(Error::new(ErrorCode::Deploy, message))
}

pub fn install_self(sum: Option<&str>) -> Result<(), String> {
    let path = std::env::current_exe().map_err(|error| error.to_string())?;
    let content = fs::read(&path).map_err(|error| error.to_string())?;
    if sum != Some(blake3::hash(&content).to_hex().as_str()) {
        return Err("the file has not arrived as it was sent".to_owned());
    }
    let folder = path.parent().ok_or("it is in no folder")?;
    let runner = folder.join("arc");
    if fs::read(&runner).ok().as_ref() != Some(&content) {
        fs::rename(&path, &runner).map_err(|error| error.to_string())?;
    }
    touch(folder);
    println!("{INSTALLED}");
    Ok(())
}

fn program(platform: Platform, given: Option<&Path>) -> Result<Vec<u8>, Error> {
    if let Some(given) = given {
        let program = fs::read(given);
        return program.map_err(|error| files::cannot_use(given, &error));
    }
    if Platform::own() == Some(platform) && test_releases().is_none() {
        let own = match cfg!(target_os = "linux") {
            true => PathBuf::from("/proc/self/exe"),
            false => std::env::current_exe().unwrap_or_default(),
        };
        return fs::read(&own).map_err(|error| files::cannot_use(&own, &error));
    }
    download(platform)
}

fn test_releases() -> Option<String> {
    let given = std::env::var("ARC_TEST_RELEASES").ok();
    given.filter(|_| cfg!(debug_assertions))
}

fn download(platform: Platform) -> Result<Vec<u8>, Error> {
    let target = platform.target();
    let failed = |problem: String| {
        let message = format!(
            "{problem}\nto use a program that you have built for {target}: --runner-binary PATH"
        );
        Error::new(ErrorCode::Deploy, message)
    };
    if VERSION.contains("-dev.") && test_releases().is_none() {
        return Err(failed(format!(
            "this arc is no release ({VERSION}), so there is none to download for the node"
        )));
    }
    let folder = std::env::temp_dir().join(format!("arc-download-{}", files::unique()));
    files::private_folder(&folder)?;
    let result = download_into(&folder, target).map_err(failed);
    let _ = fs::remove_dir_all(&folder);
    result
}

fn download_into(folder: &Path, target: &str) -> Result<Vec<u8>, String> {
    let name = format!("arc-{VERSION}-{target}");
    let archive = format!("{name}.tar.gz");
    let given = test_releases();
    let releases = given.as_deref().unwrap_or(RELEASES);
    for file in ["SHA256SUMS", &archive] {
        let url = format!("{releases}/arc-v{VERSION}/{file}");
        let mut curl = Command::new("curl");
        curl.args(["-fsSL", "--retry", "2", "--connect-timeout", "10"]);
        if given.is_none() {
            curl.args(["--proto", "=https"]);
        }
        run(curl.arg("-o").arg(folder.join(file)).arg(&url))
            .map_err(|problem| format!("cannot download {url}: {problem}"))?;
    }
    let sums = fs::read_to_string(folder.join("SHA256SUMS")).map_err(|error| error.to_string())?;
    let sum = sum_of(&folder.join(&archive)).map_err(|error| error.to_string())?;
    if expected(&sums, &archive) != Some(&sum) {
        return Err(format!(
            "{archive} does not have the sum that SHA256SUMS names, so it is not installed"
        ));
    }
    run(Command::new("tar")
        .arg("-xzf")
        .arg(folder.join(&archive))
        .arg("-C")
        .arg(folder)
        .arg(format!("{name}/arc")))
    .map_err(|problem| format!("cannot unpack {archive}: {problem}"))?;
    fs::read(folder.join(&name).join("arc")).map_err(|error| error.to_string())
}

fn run(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.stdin(Stdio::null()).output();
    let output = output.map_err(|error| format!("cannot start {program}: {error}"))?;
    match output.status.success() {
        true => Ok(()),
        false => Err(printable(String::from_utf8_lossy(&output.stderr).trim())),
    }
}

fn expected<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    let mut lines = sums.lines().filter_map(|line| line.split_once(' '));
    let line = lines.find(|(_, name)| name.trim_start_matches([' ', '*']) == file);
    line.map(|(sum, _)| sum)
}

fn sum_of(path: &Path) -> io::Result<String> {
    let mut sum = Sha256::new();
    io::copy(&mut File::open(path)?, &mut sum)?;
    let bytes = sum.finalize();
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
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
        let is_old = files::age(&folder.join(USED)).is_some_and(|age| age > KEPT);
        if is_old && name != VERSION && !is_needed(&name) {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sum_belongs_to_its_file() {
        let sums = "aa  arc-1-x.tar.gz\nbb *arc-1-y.tar.gz\ncc  arc-1-y.tar.gz.old\n";
        assert_eq!(expected(sums, "arc-1-x.tar.gz"), Some("aa"));
        assert_eq!(expected(sums, "arc-1-y.tar.gz"), Some("bb"));
        assert_eq!(expected(sums, "arc-1-z.tar.gz"), None);
    }

    #[test]
    fn the_command_needs_no_quotes() {
        let plain = |c: char| c.is_ascii_alphanumeric() || "~/.- ".contains(c);
        assert!(runner_command(true).chars().all(plain));
    }

    #[test]
    fn systems_are_known_by_their_own_names() {
        assert_eq!(Platform::of("Darwin", "arm64"), Some(Platform::MacArm));
        assert_eq!(Platform::of("Linux", "x86_64"), Some(Platform::LinuxIntel));
        assert_eq!(Platform::of("Darwin", "x86_64"), None);
        assert_eq!(Platform::of("FreeBSD", "amd64"), None);
        for platform in [Platform::MacArm, Platform::LinuxIntel, Platform::LinuxArm] {
            let name = serde_json::to_value(platform).unwrap();
            assert_eq!(name, platform.target());
        }
    }
}
