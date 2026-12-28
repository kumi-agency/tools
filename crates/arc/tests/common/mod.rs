#![allow(dead_code)]

mod server;
mod wire;

use std::env::consts::EXE_SUFFIX;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use arc::model::VERSION;
use serde_json::Value;
use server::Server;

pub const HELPER: &str = env!("CARGO_BIN_EXE_ssh-for-tests");

pub struct Bench {
    pub root: PathBuf,
    pub near: PathBuf,
    pub far: PathBuf,
    pub gate: Gate,
    daemon: Daemon,
    others: Vec<Other>,
}

pub struct Other {
    pub far: PathBuf,
    pub gate: Gate,
    daemon: Daemon,
}

#[derive(Default)]
pub struct Setup<'a> {
    pub daemon: &'a str,
    pub client: &'a str,
    pub is_bare: bool,
}

#[derive(Debug)]
pub struct Output {
    pub exit: i32,
    pub out: String,
    pub error: String,
    pub took: Duration,
}

pub fn slashes(text: &str) -> String {
    match cfg!(windows) {
        true => text.replace('\\', "/"),
        false => text.to_owned(),
    }
}

impl Output {
    fn has(&self, text: &str) -> bool {
        slashes(&(self.out.clone() + &self.error)).contains(&slashes(text))
    }

    #[track_caller]
    pub fn json(&self) -> Value {
        let mut lines = self.out.lines();
        let line = lines.next().unwrap_or_else(|| panic!("{self:?}"));
        let json = serde_json::from_str(line).unwrap_or_else(|_| panic!("{self:?}"));
        assert_eq!(lines.next(), None, "{}", self.out);
        json
    }

    #[track_caller]
    pub fn ok(self) -> Self {
        assert_eq!(self.exit, 0, "{self:?}");
        self
    }

    #[track_caller]
    pub fn failed(self, exit: i32) -> Self {
        assert_eq!(self.exit, exit, "{self:?}");
        self
    }

    #[track_caller]
    pub fn says(self, text: &str) -> Self {
        assert!(self.has(text), "no '{text}' in {self:#?}");
        self
    }

    #[track_caller]
    pub fn never_says(self, text: &str) -> Self {
        assert!(!self.has(text), "'{text}' in {self:#?}");
        self
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn run(program: &str, args: &[&str]) {
    let output = Command::new(program).args(args).output().unwrap();
    assert!(output.status.success(), "{program} {args:?}: {output:?}");
}

pub fn link(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    if fs::hard_link(from, to).is_err() {
        fs::copy(from, to).unwrap();
    }
}

fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_str().unwrap();
    text.strip_prefix(r"\\?\")
        .map_or(path.clone(), PathBuf::from)
}

pub fn executable(path: &Path) {
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    #[cfg(windows)]
    let _ = path;
}

pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::MetadataExt::mode(&path.metadata().unwrap()) & 0o111 == 0o111;
    #[cfg(windows)]
    path.is_file()
}

pub fn program(folder: &Path, name: &str, text: &str) {
    if cfg!(windows) {
        put(folder, &format!("{name}.sh"), text);
        let place = folder.join(format!("{name}.exe"));
        if !place.exists() {
            link(Path::new(HELPER), &place);
        }
        return;
    }
    executable(&put(folder, name, text));
}

pub fn symlink(target: impl AsRef<Path>, at: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, at) = (target.as_ref(), at.as_ref());
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, at);
    #[cfg(windows)]
    match at.parent().unwrap().join(target).is_dir() {
        true => std::os::windows::fs::symlink_dir(target, at),
        false => std::os::windows::fs::symlink_file(target, at),
    }
}

pub fn in_url(path: &Path) -> String {
    let path = slashes(path.to_str().unwrap());
    match cfg!(windows) {
        true => format!("/{path}"),
        false => path,
    }
}

pub fn quoted(text: &str) -> String {
    ash::text::command_line(&[text])
}

pub fn in_shell(path: &Path) -> String {
    let path = path.to_str().unwrap();
    match path.split_once(':') {
        Some((disk, rest)) if cfg!(windows) => {
            format!("/{}{}", disk.to_lowercase(), rest.replace('\\', "/"))
        }
        _ => path.to_owned(),
    }
}

#[cfg(unix)]
pub const STOPS: [i32; 2] = [libc::SIGTERM, libc::SIGINT];
#[cfg(windows)]
pub const STOPS: [i32; 1] = [2];

pub fn can_be_stopped(command: &mut Command) {
    #[cfg(unix)]
    let _ = command;
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{
            Console::AllocConsole, Threading::CREATE_NEW_PROCESS_GROUP,
        };

        unsafe { AllocConsole() };
        std::os::windows::process::CommandExt::creation_flags(command, CREATE_NEW_PROCESS_GROUP);
    }
}

pub fn stop(child: &Child, signal: i32) {
    #[cfg(unix)]
    let done = unsafe { libc::kill(child.id() as i32, signal) } == 0;
    #[cfg(windows)]
    let done = {
        use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};

        assert_eq!(signal, STOPS[0]);
        unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) != 0 }
    };
    assert!(done);
}

fn wrap_ssh(folder: &Path, config: &str) {
    let wrapper = folder.join(format!("ssh{EXE_SUFFIX}"));
    if stands_in() {
        return link(Path::new(HELPER), &wrapper);
    }
    let ssh = find("ssh");
    let script = format!("#!/bin/sh\nexec {} -F {config} \"$@\"\n", ssh.display());
    fs::write(&wrapper, script).unwrap();
    executable(&wrapper);
}

fn runner(far: &Path) -> PathBuf {
    far.join(format!(
        ".local/share/arc/runners/{VERSION}/arc{EXE_SUFFIX}"
    ))
}

pub fn stands_in() -> bool {
    cfg!(windows) || env::var_os("ARC_TEST_STAND_IN").is_some()
}

enum Daemon {
    Real(Child),
    StandIn(Server),
}

impl Daemon {
    fn stop(&mut self) {
        match self {
            Self::Real(child) => {
                let _ = child.kill();
                let _ = child.wait();
            }
            Self::StandIn(server) => server.stop(),
        }
    }
}

fn serve(root: &Path, name: &str, far: &Path, settings: &str) -> (Gate, Daemon) {
    if stands_in() {
        let server = Server::start(root, far, settings);
        let gate = Gate::new(server.port);
        let ports = fs::read_to_string(root.join("ports")).unwrap_or_default();
        let names: &[&str] = match name {
            "sshd" => &["box", "gpu-01"],
            name => &[name],
        };
        let lines = names.iter().map(|name| format!("{name} {}\n", gate.port));
        fs::write(root.join("ports"), ports + &lines.collect::<String>()).unwrap();
        return (gate, Daemon::StandIn(server));
    }
    let _ = fs::create_dir_all("/run/sshd");
    let file = root.join(format!("{name}_config"));
    let log = root.join(format!("{name}.log"));
    let start = Instant::now();
    loop {
        let port = free_port();
        let config = format!(
            "{}\nPort {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\n\
             PidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nMaxStartups 100\nMaxSessions 100\nSetEnv HOME={}\n",
            settings.replace("@FAR@", far.to_str().unwrap()),
            root.join("host").display(),
            root.join("authorized").display(),
            far.display(),
        );
        fs::write(&file, config).unwrap();
        let mut daemon = Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f", file.to_str().unwrap()])
            .stdin(Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        loop {
            let said = fs::read_to_string(&log).unwrap();
            if said.contains("Server listening") {
                return (Gate::new(port), Daemon::Real(daemon));
            }
            assert!(start.elapsed().as_secs() < 10, "{said}");
            if daemon.try_wait().unwrap().is_some() {
                assert!(said.contains("in use"), "{said}");
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Bench {
    pub fn new() -> Self {
        Self::with(Setup::default())
    }

    pub fn with(setup: Setup) -> Self {
        let bench = Self::without_node(setup);
        let nodes = format!(
            "[nodes.box]\nssh = \"box\"\nplatform = \"{}\"\n",
            arc::deploy::Platform::own().unwrap().target()
        );
        let folder = bench.near.join(".config/arc");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("nodes.toml"), nodes).unwrap();
        bench
    }

    pub fn without_node(setup: Setup) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::SeqCst);
        let root = env::temp_dir().join(format!("arc-test-{}-{count}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let root = plain(root);
        let (near, far) = (root.join("near"), root.join("far"));
        for folder in [&near.join("bin"), &far] {
            fs::create_dir_all(folder).unwrap();
        }
        let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
        for key in ["host", "user"] {
            if stands_in() {
                fs::write(root.join(format!("{key}.pub")), format!("{key}\n")).unwrap();
                continue;
            }
            run(
                "ssh-keygen",
                &["-q", "-t", "ed25519", "-N", "", "-f", &path(key)],
            );
        }
        fs::copy(root.join("user.pub"), root.join("authorized")).unwrap();
        let (gate, daemon) = serve(&root, "sshd", &far, setup.daemon);

        let host = fs::read_to_string(root.join("host.pub")).unwrap();
        fs::write(root.join("known"), format!("box {host}")).unwrap();
        let config = format!(
            "{}\nHost box gpu-01\nHostName 127.0.0.1\nHostKeyAlias box\nPort {}\nIdentityFile {}\n\
             IdentitiesOnly yes\nUserKnownHostsFile {}\nGlobalKnownHostsFile /dev/null\n",
            setup.client,
            gate.port,
            path("user"),
            path("known"),
        );
        fs::write(root.join("ssh_config"), config).unwrap();
        wrap_ssh(&near.join("bin"), &path("ssh_config"));

        if cfg!(windows) {
            let program = Path::new(env!("CARGO_BIN_EXE_arc"));
            link(program, &near.join("bin/arc.exe"));
        }
        let bench = Self {
            root,
            near,
            far,
            gate,
            daemon,
            others: Vec::new(),
        };
        if !setup.is_bare {
            link(Path::new(env!("CARGO_BIN_EXE_arc")), &bench.runner());
        }
        bench
    }

    pub fn program(&self) -> PathBuf {
        let program = PathBuf::from(env!("CARGO_BIN_EXE_arc"));
        if cfg!(unix) {
            return program;
        }
        self.near.join("bin/arc.exe")
    }

    pub fn runner(&self) -> PathBuf {
        runner(&self.far)
    }

    pub fn add(&mut self, name: &str, lines: &str) {
        let far = self.root.join(name);
        fs::create_dir_all(&far).unwrap();
        let (gate, daemon) = serve(&self.root, name, &far, "");
        link(Path::new(env!("CARGO_BIN_EXE_arc")), &runner(&far));
        let append = |path: PathBuf, text: String| {
            let before = fs::read_to_string(&path).unwrap();
            fs::write(path, before + &text).unwrap();
        };
        let path = |name: &str| self.root.join(name).to_str().unwrap().to_owned();
        let host = fs::read_to_string(self.root.join("host.pub")).unwrap();
        append(self.root.join("known"), format!("{name} {host}"));
        let host = format!(
            "Host {name}\nHostName 127.0.0.1\nHostKeyAlias {name}\nPort {}\nIdentityFile {}\n\
             IdentitiesOnly yes\nUserKnownHostsFile {}\nGlobalKnownHostsFile /dev/null\n",
            gate.port,
            path("user"),
            path("known"),
        );
        append(self.root.join("ssh_config"), host);
        let node = format!(
            "[nodes.{name}]\nssh = \"{name}\"\nplatform = \"{}\"\n{lines}\n",
            arc::deploy::Platform::own().unwrap().target()
        );
        append(self.near.join(".config/arc/nodes.toml"), node);
        self.others.push(Other { far, gate, daemon });
    }

    pub fn other(&self, name: &str) -> &Other {
        let far = self.root.join(name);
        self.others.iter().find(|other| other.far == far).unwrap()
    }

    pub fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = Command::new(self.program());
        let path = env::var_os("PATH").unwrap_or_default();
        let path = [self.near.join("bin")]
            .into_iter()
            .chain(env::split_paths(&path));
        command
            .args(args)
            .current_dir(&self.near)
            .env("PATH", env::join_paths(path).unwrap())
            .env("HOME", &self.near)
            .env("USERPROFILE", &self.near)
            .env("ARC_SESSION", "test")
            .env("MSYS2_ARG_CONV_EXCL", "*")
            .stdin(Stdio::null());
        for name in ["ASH_SESSION", "CLAUDE_CODE_SESSION_ID", "ASH_RUN"] {
            command.env_remove(name);
        }
        command
    }

    pub fn arc<S: AsRef<OsStr>>(&self, args: &[S]) -> Output {
        finish(self.command(args))
    }

    pub fn put(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        put(&self.far, name, text)
    }

    pub fn text(&self, name: &str) -> String {
        fs::read_to_string(self.far.join(name)).unwrap()
    }
}

pub const SERVER: &str = r#"
import socket, sys
server = socket.create_server(("127.0.0.1", int(sys.argv[1])))
while True:
    client = server.accept()[0]
    try:
        client.recv(9999)
        client.sendall(f"HTTP/1.0 {sys.argv[2]} X\r\n\r\n".encode())
    except OSError:
        pass
    client.close()
"#;

pub fn put(folder: &Path, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.daemon.stop();
        self.gate.cut();
        for other in &mut self.others {
            other.daemon.stop();
            other.gate.cut();
        }
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

pub fn finish(mut command: Command) -> Output {
    let start = Instant::now();
    let output = command.output().unwrap();
    Output {
        exit: output.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        error: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: start.elapsed(),
    }
}

pub fn find(program: &str) -> PathBuf {
    let path = env::var_os("PATH").unwrap();
    let mut found = env::split_paths(&path).map(|folder| folder.join(program));
    found
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("the tests need {program}"))
}

pub struct Gate {
    pub port: u16,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    connections: Vec<TcpStream>,
    is_frozen: bool,
    is_closed: bool,
    received: u64,
    sent: u64,
}

impl Gate {
    fn new(to: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for near in listener.incoming() {
                let Ok(near) = near else { return };
                let mut state = shared.lock().unwrap();
                if state.is_closed {
                    continue;
                }
                let Ok(far) = TcpStream::connect(("127.0.0.1", to)) else {
                    continue;
                };
                for (from, to, is_sent) in [(&near, &far, true), (&far, &near, false)] {
                    let _ = from.set_nodelay(true);
                    let from = from.try_clone().unwrap();
                    let to = to.try_clone().unwrap();
                    let shared = Arc::clone(&shared);
                    thread::spawn(move || pass(from, to, is_sent, &shared));
                }
                state.connections.extend([near, far]);
            }
        });
        Self { port, state }
    }

    pub fn cut(&self) {
        let mut state = self.state.lock().unwrap();
        for connection in state.connections.drain(..) {
            let _ = connection.shutdown(Shutdown::Both);
        }
    }

    pub fn close(&self) {
        self.state.lock().unwrap().is_closed = true;
        self.cut();
    }

    pub fn freeze(&self) {
        self.state.lock().unwrap().is_frozen = true;
    }

    pub fn open(&self) {
        let mut state = self.state.lock().unwrap();
        (state.is_closed, state.is_frozen) = (false, false);
    }

    pub fn received(&self) -> u64 {
        self.state.lock().unwrap().received
    }

    pub fn sent(&self) -> u64 {
        self.state.lock().unwrap().sent
    }
}

fn pass(mut from: TcpStream, mut to: TcpStream, is_sent: bool, state: &Mutex<State>) {
    let mut piece = vec![0; 64 << 10];
    let mut is_dead = false;
    while let Ok(count @ 1..) = from.read(&mut piece) {
        {
            let mut state = state.lock().unwrap();
            is_dead |= state.is_frozen;
            if is_dead {
                continue;
            }
            match is_sent {
                true => state.sent += count as u64,
                false => state.received += count as u64,
            }
        }
        if to.write_all(&piece[..count]).is_err() {
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Both);
}

#[track_caller]
pub fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed().as_secs() < 20, "never: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}
