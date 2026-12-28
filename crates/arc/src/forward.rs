use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::client::{self, Connection, How};
use crate::files;
use crate::model::{Error, ErrorCode, printable};
use crate::request::{Caller, Reply, Request};
use crate::transport::{Ssh, Target};

#[cfg(unix)]
#[path = "forward/unix.rs"]
mod keeper;
#[cfg(windows)]
#[path = "forward/windows.rs"]
mod keeper;

pub const COMMAND: &str = "__forward";
const MAX_CONNECTIONS: usize = 100;
const PIECE: usize = 64 << 10;
const FOLDER: &str = "forwards";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub local: u16,
    pub target: Target,
}

impl Route {
    pub fn parse(text: &str) -> Result<Self, String> {
        let port = |text: &str, least: u16| {
            let port = text.parse().ok().filter(|port| *port >= least);
            port.ok_or_else(|| format!("'{text}' is no port"))
        };
        let (before, last) = match text.rsplit_once(':') {
            Some((before, last)) => (Some(before), last),
            None => (None, text),
        };
        let remote = port(last, 1)?;
        let (local, host) = match before.map(|before| before.split_once(':')) {
            None => (remote, "localhost"),
            Some(Some((local, host))) => (port(local, 0)?, host),
            Some(None) => {
                let local = before.unwrap_or_default();
                let hint = |_| {
                    format!(
                        "'{local}' is no port; to reach another host from the node: LOCAL:HOST:PORT"
                    )
                };
                (port(local, 0).map_err(hint)?, "localhost")
            }
        };
        let bare = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'));
        let is_wrong = |c: char| c.is_whitespace() || c.is_control() || "[]/@".contains(c);
        let host_is_wrong = match bare {
            Some(address) => address.parse::<Ipv6Addr>().is_err(),
            None => host.is_empty() || host.starts_with('-') || host.contains(is_wrong),
        };
        if host_is_wrong || (bare.is_none() && host.contains(':')) {
            return Err(format!(
                "'{host}' is no host; an IPv6 address stands in brackets, as in 8080:[::1]:80"
            ));
        }
        Ok(Self {
            local,
            target: Target {
                host: bare.unwrap_or(host).to_owned(),
                port: remote,
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forward {
    #[serde(default)]
    schema: u32,
    pub port: u16,
    pub addresses: Vec<SocketAddr>,
    pub node: String,
    pub destination: String,
    pub target: Target,
    pub caller: Caller,
    pid: i32,
    pub problem: Option<String>,
}

impl fmt::Display for Forward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let addresses: Vec<String> = self.addresses.iter().map(SocketAddr::to_string).collect();
        let addresses = addresses.join(", ");
        write!(f, "{addresses} -> {} {}", self.node, self.target)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    pub node: String,
    pub destination: String,
    pub port: u16,
    pub target: Target,
    #[serde(default)]
    pub is_windows: bool,
    pub address: Option<IpAddr>,
    pub caller: Caller,
}

fn folder() -> Result<PathBuf, Error> {
    let folder = files::state()?.join(FOLDER);
    files::private_folder(&folder)?;
    Ok(folder)
}

fn record(folder: &Path, port: u16) -> PathBuf {
    folder.join(format!("{port}.json"))
}

fn lock(folder: &Path, port: u16) -> PathBuf {
    folder.join(format!("{port}.lock"))
}

pub fn list() -> Result<Vec<Forward>, Error> {
    let folder = folder()?;
    let entries = folder
        .read_dir()
        .map_err(|error| files::cannot_use(&folder, &error))?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let port = path
            .file_stem()
            .and_then(|name| name.to_str()?.parse().ok());
        let Some(port) = port else { continue };
        if let Some(_free) = files::lock(&lock(&folder, port), false)? {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        found.extend(files::load_known::<Forward>(&path)?);
    }
    found.sort_by_key(|forward| forward.port);
    Ok(found)
}

pub fn open(wanted: &Wanted) -> Result<Forward, Error> {
    let failed = |error: io::Error| Error::io(format!("cannot start the forward: {error}"));
    let wanted = serde_json::to_string(wanted).map_err(|error| failed(error.into()))?;
    let mut command = Command::new(files::program().map_err(failed)?);
    command
        .args([COMMAND, &wanted])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = keeper::spawn(&mut command).map_err(failed)?;
    let mut said = String::new();
    let from = child.stdout.as_mut().expect("it was asked for");
    from.read_to_string(&mut said).map_err(failed)?;
    let said: Result<Result<Forward, Error>, _> = serde_json::from_str(&said);
    said.map_err(|_| Error::io("the forward has ended before it began"))?
}

pub fn close(forward: &Forward) -> Result<(), Error> {
    let folder = folder()?;
    let lock = lock(&folder, forward.port);
    let start = Instant::now();
    loop {
        if files::lock(&lock, false)?.is_some() {
            let _ = std::fs::remove_file(record(&folder, forward.port));
            return Ok(());
        }
        keeper::end(forward.pid, start.elapsed() > Duration::from_secs(2));
        if start.elapsed() > Duration::from_secs(4) {
            let message = format!("process {} does not end", forward.pid);
            return Err(Error::io(message));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

pub fn reach(
    connection: &mut Connection,
    target: &Target,
) -> Result<Result<IpAddr, String>, Error> {
    let request = Request::Reach {
        host: target.host.clone(),
        port: target.port,
    };
    match connection.ask(&request)? {
        Reply::Reached(found) => Ok(found),
        _ => Err(Error::new(ErrorCode::Protocol, "this is no answer to that")),
    }
}

pub fn main(wanted: Option<&str>) -> ExitCode {
    if keeper::stay().is_err() {
        return ExitCode::FAILURE;
    }
    let wanted = wanted.and_then(|wanted| serde_json::from_str(wanted).ok());
    let Some(wanted) = wanted else {
        return ExitCode::FAILURE;
    };
    let held = hold(&wanted);
    let said = held.as_ref().map(|(forward, ..)| forward);
    let said = serde_json::to_string(&said).unwrap_or_default();
    let mut out = io::stdout();
    let _ = out.write_all(said.as_bytes()).and_then(|()| out.flush());
    if keeper::close_output().is_err() {
        return ExitCode::FAILURE;
    }
    let Ok((forward, listeners, _lock)) = held else {
        return ExitCode::FAILURE;
    };
    let ssh = Ssh {
        destination: wanted.destination,
        is_windows: wanted.is_windows,
    };
    let keeper = Arc::new(Keeper {
        ssh,
        forward: Mutex::new(forward),
        address: Mutex::new(None),
        open: Mutex::new(0),
        closed: Condvar::new(),
    });
    let threads: Vec<_> = listeners
        .into_iter()
        .map(|listener| {
            let keeper = Arc::clone(&keeper);
            thread::spawn(move || keeper.accept(&listener))
        })
        .collect();
    for thread in threads {
        let _ = thread.join();
    }
    ExitCode::SUCCESS
}

type Held = (Forward, Vec<TcpListener>, std::fs::File);

fn hold(wanted: &Wanted) -> Result<Held, Error> {
    let folder = folder()?;
    let (port, listeners) = listen(wanted.port, wanted.address)?;
    let lock = hold_lock(&lock(&folder, port))?.ok_or_else(|| busy(port))?;
    let addresses = listeners.iter().map(TcpListener::local_addr);
    let addresses: io::Result<Vec<SocketAddr>> = addresses.collect();
    let forward = Forward {
        schema: files::FORMAT,
        port,
        addresses: addresses.map_err(|error| Error::io(error.to_string()))?,
        node: wanted.node.clone(),
        destination: wanted.destination.clone(),
        target: wanted.target.clone(),
        caller: wanted.caller.clone(),
        pid: std::process::id().cast_signed(),
        problem: None,
    };
    files::save(&record(&folder, port), &forward)?;
    Ok((forward, listeners, lock))
}

fn hold_lock(path: &Path) -> Result<Option<std::fs::File>, Error> {
    for _ in 0..50 {
        if let Some(lock) = files::lock(path, false)? {
            return Ok(Some(lock));
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(None)
}

pub fn busy(port: u16) -> Error {
    let message = format!("port {port} of this machine is in use");
    Error::new(ErrorCode::Port, message)
}

fn listen(port: u16, address: Option<IpAddr>) -> Result<(u16, Vec<TcpListener>), Error> {
    let bind = |address: IpAddr, port: u16| {
        let here = SocketAddr::new(address, port);
        let limit = Duration::from_millis(200);
        let is_other = |one: &TcpStream| one.local_addr().ok() != one.peer_addr().ok();
        let other = TcpStream::connect_timeout(&here, limit).ok();
        if port != 0 && other.as_ref().is_some_and(is_other) {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        TcpListener::bind(here)
    };
    let explain = |address: IpAddr, error: io::Error| match error.kind() {
        io::ErrorKind::AddrInUse => busy(port),
        io::ErrorKind::PermissionDenied => {
            let message = format!("only root can listen on port {port} of this machine");
            Error::new(ErrorCode::Port, message)
        }
        _ => {
            let message = format!(
                "cannot listen on {}: {error}",
                SocketAddr::new(address, port)
            );
            Error::new(ErrorCode::Port, message)
        }
    };
    let port_of = |listener: &TcpListener| {
        let address = listener.local_addr();
        address.map_or(port, |address| address.port())
    };
    if let Some(address) = address {
        let listener = bind(address, port).map_err(|error| explain(address, error))?;
        return Ok((port_of(&listener), vec![listener]));
    }
    let (four, six) = (Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into());
    let mut tries = 20;
    loop {
        let first = bind(four, port).map_err(|error| explain(four, error))?;
        let found = port_of(&first);
        match bind(six, found) {
            Ok(second) => return Ok((found, vec![first, second])),
            Err(error) if error.kind() != io::ErrorKind::AddrInUse => {
                return Ok((found, vec![first]));
            }
            Err(_) if port == 0 && tries > 0 => tries -= 1,
            Err(error) => return Err(explain(six, error)),
        }
    }
}

struct Keeper {
    ssh: Ssh,
    forward: Mutex<Forward>,
    address: Mutex<Option<IpAddr>>,
    open: Mutex<usize>,
    closed: Condvar,
}

impl Keeper {
    fn accept(self: &Arc<Self>, listener: &TcpListener) {
        loop {
            {
                let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
                let is_full = |open: &mut usize| *open >= MAX_CONNECTIONS;
                let open = self.closed.wait_while(open, is_full);
                *open.unwrap_or_else(PoisonError::into_inner) += 1;
            }
            let near = loop {
                match listener.accept() {
                    Ok((near, _)) => break near,
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            };
            let keeper = Arc::clone(self);
            thread::spawn(move || {
                let problem = keeper.carry(&near).err();
                keeper.note(problem);
                let mut open = keeper.open.lock().unwrap_or_else(PoisonError::into_inner);
                *open -= 1;
                keeper.closed.notify_all();
            });
        }
    }

    fn carry(&self, near: &TcpStream) -> Result<(), String> {
        let target = self.forward().target.clone();
        let _ = near.set_nodelay(true);
        let address = self.address(&target)?;
        let stream = self.ssh.connect(address.as_ref().unwrap_or(&target));
        let mut stream = stream.map_err(|error| error.message)?;
        let to = stream.to.take().expect("it is there");
        let mut from = stream.from.take().expect("it is there");
        let up = near.try_clone().map_err(|error| error.to_string())?;
        thread::spawn(move || {
            let mut to = to;
            let mut up = up;
            let _ = copy(&mut up, &mut to);
        });
        let has_answered = copy(&mut from, &mut &*near);
        let _ = near.shutdown(Shutdown::Write);
        if has_answered.is_ok() {
            stream.process.wait();
        }
        let end = stream.process.end(Duration::ZERO);
        let _ = near.shutdown(Shutdown::Both);
        if let Ok(0) = has_answered {
            *self.address.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.address(&target)?;
        }
        match has_answered {
            Ok(0) if end.said.to_lowercase().contains("forwarding") => Err(format!(
                "a connection to {target} was refused there; most likely nothing listens yet"
            )),
            Ok(0) => stream
                .process
                .failure(&end)
                .map_or(Ok(()), |error| Err(error.message)),
            _ => Ok(()),
        }
    }

    fn address(&self, target: &Target) -> Result<Option<Target>, String> {
        if !self.ssh.is_windows {
            return Ok(None);
        }
        let known = *self.address.lock().unwrap_or_else(PoisonError::into_inner);
        let address = match known {
            Some(address) => address,
            None => {
                let connection = client::open_installed(&self.ssh, How::default());
                let found = connection.and_then(|mut one| reach(&mut one, target));
                let found = found.map_err(|error| error.message)?;
                found.map_err(|problem| format!("cannot connect to {target} there: {problem}"))?
            }
        };
        *self.address.lock().unwrap_or_else(PoisonError::into_inner) = Some(address);
        Ok(Some(Target {
            host: address.to_string(),
            port: target.port,
        }))
    }

    fn forward(&self) -> std::sync::MutexGuard<'_, Forward> {
        self.forward.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, problem: Option<String>) {
        let problem = problem.map(|problem| printable(&problem));
        let mut forward = self.forward();
        if forward.problem != problem {
            forward.problem = problem;
            let saved = folder().and_then(|folder| {
                let path = record(&folder, forward.port);
                files::save(&path, &*forward)
            });
            let _ = saved;
        }
    }
}

fn copy(from: &mut impl Read, to: &mut impl Write) -> io::Result<u64> {
    let mut piece = vec![0; PIECE];
    let mut all = 0;
    loop {
        let count = match from.read(&mut piece) {
            Ok(0) => return Ok(all),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(all),
        };
        to.write_all(&piece[..count])?;
        to.flush()?;
        all += count as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_names_two_ports() {
        let route = |text: &str| {
            let route = Route::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"));
            (route.local, route.target.to_string())
        };
        assert_eq!(route("8080"), (8080, "localhost:8080".to_owned()));
        assert_eq!(route("18080:8080"), (18080, "localhost:8080".to_owned()));
        assert_eq!(route("0:80"), (0, "localhost:80".to_owned()));
        assert_eq!(route("5432:db:5432"), (5432, "db:5432".to_owned()));
        assert_eq!(route("80:[::1]:81"), (80, "[::1]:81".to_owned()));
        for wrong in [
            "", "0", "70000", "a", "db:80", "1:", "1::80", "1:-x:80", "1:a b:80", "1:::1:80",
            "1:[x]:80", "x:db:80", "1:u@h:80", "-1",
        ] {
            assert!(Route::parse(wrong).is_err(), "{wrong}");
        }
        assert!(
            Route::parse("db:80")
                .unwrap_err()
                .contains("LOCAL:HOST:PORT")
        );
    }

    #[test]
    fn a_forward_of_the_first_version_is_known() {
        let forward: Forward =
            files::check_format(include_str!("../tests/formats/early/forward.json"));
        assert_eq!(forward.port, 42683);
    }
}
