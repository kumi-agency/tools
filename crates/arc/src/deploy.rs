use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::files::{self, RUNNERS};
use crate::installed::{INSTALL, INSTALLED, NEW};
use crate::model::{Error, ErrorCode, VERSION, printable};
use crate::transport::{End, Reuse, Ssh};

pub const RELEASES: &str = "https://github.com/kumi-agency/tools/releases";
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "aarch64-apple-darwin")]
    MacArm,
    #[serde(rename = "x86_64-unknown-linux-musl")]
    LinuxIntel,
    #[serde(rename = "aarch64-unknown-linux-musl")]
    LinuxArm,
    #[serde(rename = "x86_64-pc-windows-msvc")]
    WindowsIntel,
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
            ("windows", "x86_64") => Some(Self::WindowsIntel),
            _ => None,
        }
    }

    pub fn target(self) -> &'static str {
        match self {
            Self::MacArm => "aarch64-apple-darwin",
            Self::LinuxIntel => "x86_64-unknown-linux-musl",
            Self::LinuxArm => "aarch64-unknown-linux-musl",
            Self::WindowsIntel => "x86_64-pc-windows-msvc",
        }
    }

    pub fn is_windows(self) -> bool {
        self == Self::WindowsIntel
    }

    fn program(self) -> &'static str {
        match self.is_windows() {
            true => "arc.exe",
            false => "arc",
        }
    }

    pub fn tags(self) -> [&'static str; 2] {
        match self {
            Self::MacArm => ["macos", "aarch64"],
            Self::LinuxIntel => ["linux", "x86_64"],
            Self::LinuxArm => ["linux", "aarch64"],
            Self::WindowsIntel => ["windows", "x86_64"],
        }
    }
}

fn version() -> String {
    let given = std::env::var("ARC_TEST_VERSION").ok();
    let given = given.filter(|_| cfg!(debug_assertions));
    given.unwrap_or_else(|| VERSION.to_owned())
}

pub fn runner_command(is_windows: bool, starts_jobs: bool) -> String {
    let jobs = if starts_jobs { " --jobs" } else { "" };
    let version = version();
    match is_windows {
        true => {
            let program = format!("{RUNNERS}/{version}/arc.exe").replace('/', r"\\\\");
            format!("{program} runner --stdio{jobs}")
        }
        false => format!("~/{RUNNERS}/{version}/arc runner --stdio{jobs}"),
    }
}

pub fn runner_program() -> String {
    format!("\"$HOME/{RUNNERS}/{}/arc\"", version())
}

pub fn detect(ssh: &Ssh) -> Result<Platform, Error> {
    const BEGIN: &str = "arc-system-begin";
    let command = format!("echo {BEGIN}; uname -s; uname -m; echo arc-system-end");
    let (end, out) = talk(ssh, &command, None)?;
    let answer = out.rsplit_once(BEGIN).map(|(_, answer)| answer);
    if answer.is_some_and(is_from_windows) {
        return detect_windows(ssh);
    }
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
            "arc does not run on {system} {machine}; it runs on Linux (x86_64, aarch64), on macOS \
             (aarch64) and on Windows (x86_64)"
        );
        Error::new(ErrorCode::Platform, message)
    })
}

fn is_from_windows(answer: &str) -> bool {
    if answer.starts_with(';') {
        return true;
    }
    let mut lines = answer.lines().map(str::trim).skip(1);
    let system = lines.next().unwrap_or_default();
    let of_unix = ["MINGW", "MSYS_NT", "CYGWIN_NT", "UCRT64", "CLANG64"];
    system == "arc-system-end" || of_unix.iter().any(|name| system.starts_with(name))
}

fn detect_windows(ssh: &Ssh) -> Result<Platform, Error> {
    const MARK: &str = "arc-machine:";
    let script = format!(
        r"$k='HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
[Console]::Out.WriteLine('{MARK}'+(Get-ItemProperty $k).PROCESSOR_ARCHITECTURE)"
    );
    let (end, out) = talk(ssh, &powershell(&script), None)?;
    let machine = out.lines().find_map(|line| line.trim().strip_prefix(MARK));
    match machine {
        Some("AMD64") => Ok(Platform::WindowsIntel),
        Some(machine) => {
            let message = format!("arc does not run on Windows {machine}, only on Windows x86_64");
            Err(Error::new(ErrorCode::Platform, message))
        }
        None => {
            let said = [&*end.said, out.trim()].join("\n");
            let said = ard::budget::elide_middle(said.trim(), 400).into_owned();
            let message = format!("PowerShell does not run commands there: {said}");
            Err(Error::new(ErrorCode::Platform, message))
        }
    }
}

fn powershell(script: &str) -> String {
    let script = format!(
        "[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false\n\
         $ProgressPreference='SilentlyContinue'\n$ErrorActionPreference='Stop'\n\
         try{{\n{script}\n}}catch{{[Console]::Error.WriteLine($_);exit 1}}"
    );
    let units: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let options = "-NoProfile -NonInteractive -InputFormat None -OutputFormat Text";
    format!("powershell {options} -EncodedCommand {}", base64(&units))
}

fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let number = three
            .iter()
            .fold(0, |sum, byte| sum << 8 | u32::from(*byte));
        let number = number << (8 * (3 - three.len()));
        for place in 0..4 {
            let sign = SIGNS[(number >> (18 - 6 * place)) as usize & 63];
            text.push(if place <= three.len() {
                sign.into()
            } else {
                '='
            });
        }
    }
    text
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
    let (command, input) = match platform.is_windows() {
        true => {
            let file = format!("{NEW}{}.exe", files::unique());
            let command = powershell(&install_on_windows(&version, &sum, &file));
            (command, archive(&file, &program))
        }
        false => (install_on_unix(&version, &sum), program),
    };
    let (end, out) = talk(ssh, &command, Some(&input))?;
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

fn install_on_unix(version: &str, sum: &str) -> String {
    let script = format!(
        "umask 077 && d=\"$HOME/{RUNNERS}/{version}\" && mkdir -p \"$d\" && t=\"$d/.new.$$\" && \
         cat >\"$t\" && chmod 700 \"$t\" && \"$t\" {INSTALL} {sum}; s=$?; rm -f \"$t\"; exit $s"
    );
    format!("sh -c '{script}'")
}

fn install_on_windows(version: &str, sum: &str, file: &str) -> String {
    let folder = RUNNERS.replace('/', "\\");
    format!(
        r"$d=Join-Path $env:USERPROFILE '{folder}\{version}'
[void][IO.Directory]::CreateDirectory($d)
Set-Location -LiteralPath $d
try{{
& $env:SystemRoot\System32\tar.exe -xmf -
if($LASTEXITCODE){{throw 'the file has not arrived as a whole'}}
& .\{file} {INSTALL} {sum}
$s=$LASTEXITCODE
}}finally{{
Remove-Item {file} -Force -ErrorAction SilentlyContinue
}}
exit $s"
    )
}

fn archive(name: &str, content: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 512;
    let mut head = [0; BLOCK];
    let mut put =
        |at: usize, text: &str| head[at..at + text.len()].copy_from_slice(text.as_bytes());
    put(0, name);
    put(100, "0000700\0");
    put(108, "0000000\0");
    put(116, "0000000\0");
    put(124, &format!("{:011o}\0", content.len()));
    put(136, "00000000000\0");
    put(148, "        ");
    put(156, "0");
    put(257, "ustar\x0000");
    let sum: u32 = head.iter().map(|byte| u32::from(*byte)).sum();
    head[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut archive = head.to_vec();
    archive.extend(content);
    archive.resize(archive.len().next_multiple_of(BLOCK) + 2 * BLOCK, 0);
    archive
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
    let result = download_into(&folder, target, platform.program()).map_err(failed);
    let _ = fs::remove_dir_all(&folder);
    result
}

fn download_into(folder: &Path, target: &str, program: &str) -> Result<Vec<u8>, String> {
    let name = format!("arc-{VERSION}-{target}");
    let archive = format!("{name}.tar.gz");
    let given = test_releases();
    let own = format!("{RELEASES}/download");
    let releases = given.as_deref().unwrap_or(&own);
    for file in ["SHA256SUMS", &archive] {
        let url = format!("{releases}/arc-v{VERSION}/{file}");
        fetch(&url, &folder.join(file), given.is_some())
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
        .args(["-xzf", &archive])
        .arg(format!("{name}/{program}"))
        .current_dir(folder))
    .map_err(|problem| format!("cannot unpack {archive}: {problem}"))?;
    fs::read(folder.join(&name).join(program)).map_err(|error| error.to_string())
}

pub fn fetch(url: &str, to: &Path, is_any_protocol: bool) -> Result<(), String> {
    let mut curl = Command::new("curl");
    curl.args(["-fsSL", "--retry", "2", "--connect-timeout", "10"]);
    curl.args(["--speed-limit", "1000", "--speed-time", "30"]);
    if !is_any_protocol {
        curl.args(["--proto", "=https"]);
    }
    run(curl.arg("-o").arg(to).arg(url))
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

pub fn sum_of(path: &Path) -> io::Result<String> {
    let mut sum = Sha256::new();
    io::copy(&mut File::open(path)?, &mut sum)?;
    let bytes = sum.finalize();
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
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
        assert!(runner_command(false, true).chars().all(plain));
        let command = runner_command(true, true);
        assert!(
            command.starts_with(r".local\\\\share\\\\arc\\\\"),
            "{command}"
        );
        assert!(
            command.ends_with(r"\\\\arc.exe runner --stdio --jobs"),
            "{command}"
        );
    }

    #[test]
    fn a_shell_of_windows_shows() {
        for answer in [
            "; uname -s; uname -m; echo arc-system-end\r\n",
            "\r\narc-system-end\r\n",
            "\nMINGW64_NT-10.0-26100\nx86_64\narc-system-end\n",
            "\r\nMSYS_NT-10.0-26100\r\nx86_64\r\narc-system-end\r\n",
        ] {
            assert!(is_from_windows(answer), "{answer:?}");
        }
        for answer in ["\nLinux\nx86_64\narc-system-end\n", "\nDarwin\narm64\n", ""] {
            assert!(!is_from_windows(answer), "{answer:?}");
        }
    }

    #[test]
    fn a_text_for_powershell_is_short_enough_for_every_shell() {
        for (text, expected) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj")] {
            assert_eq!(base64(text.as_bytes()), expected);
        }
        let sum = "0".repeat(64);
        let file = format!("new-{}.exe", files::unique());
        let command = powershell(&install_on_windows("10.10.10-dev.01234567", &sum, &file));
        assert!(command.len() < 6000, "{}", command.len());
        let plain = |c: char| c.is_ascii_alphanumeric() || "+/=- ".contains(c);
        assert!(command.chars().all(plain));
    }

    #[test]
    fn tar_understands_the_archive() {
        let folder = std::env::temp_dir().join(files::unique());
        fs::create_dir(&folder).unwrap();
        for size in [0, 1, 512, 100_000] {
            let content: Vec<u8> = (0..size).map(|index| index as u8).collect();
            let mut tar = Command::new("tar")
                .args(["-xmf", "-"])
                .current_dir(&folder)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let archive = archive("new-1.exe", &content);
            tar.stdin.take().unwrap().write_all(&archive).unwrap();
            assert!(tar.wait().unwrap().success(), "{size}");
            assert_eq!(fs::read(folder.join("new-1.exe")).unwrap(), content);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn systems_are_known_by_their_own_names() {
        assert_eq!(Platform::of("Darwin", "arm64"), Some(Platform::MacArm));
        assert_eq!(Platform::of("Linux", "x86_64"), Some(Platform::LinuxIntel));
        assert_eq!(Platform::of("Darwin", "x86_64"), None);
        assert_eq!(Platform::of("FreeBSD", "amd64"), None);
        for platform in [
            Platform::MacArm,
            Platform::LinuxIntel,
            Platform::LinuxArm,
            Platform::WindowsIntel,
        ] {
            let name = serde_json::to_value(platform).unwrap();
            assert_eq!(name, platform.target());
        }
    }
}
