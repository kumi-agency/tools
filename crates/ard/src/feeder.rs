use std::io::{self, IsTerminal};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_millis(250);

#[cfg(unix)]
const MAX_ANCESTORS: usize = 16;

const SHELLS: [&str; 22] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ash",
    "ksh",
    "ksh93",
    "mksh",
    "oksh",
    "lksh",
    "pdksh",
    "yash",
    "fish",
    "csh",
    "tcsh",
    "busybox",
    "nu",
    "elvish",
    "xonsh",
    "cmd",
    "powershell",
    "pwsh",
];

#[cfg(unix)]
const WRAPPERS: [&str; 10] = [
    "timeout", "gtimeout", "time", "gtime", "sudo", "doas", "flock", "strace", "ltrace", "chronic",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Stdin,
    Directory(Option<Unread>),
    Unclear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    Empty,
    Silent,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    Nothing,
    Given,
    Silent,
    Maybe,
    Around,
    Above,
    Commands,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
enum Feeder {
    Shell,
    Launcher,
    Shared,
    Program,
    Group,
    Mixed,
    Inherited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    Ended,
    Silent,
}

pub fn choose(asks_for_directory: bool) -> Source {
    sys::look(
        Source::Directory(None),
        Source::Directory(Some(Unread::Silent)),
        move |feeder, state| decide(feeder, asks_for_directory, state),
    )
}

pub fn offer() -> Offer {
    sys::look(Offer::Nothing, Offer::Silent, |feeder, state| {
        offered(feeder, state)
    })
}

pub fn state() -> State {
    sys::look(State::Ended, State::Silent, |_, state| {
        state(Duration::ZERO)
    })
}

pub fn is_empty() -> bool {
    let is_over = |_, state: &dyn Fn(Duration) -> State| state(PATIENCE) == State::Ended;
    sys::look(true, false, is_over)
}

fn offered(feeder: Feeder, state: impl Fn(Duration) -> State) -> Offer {
    let patience = match feeder {
        Feeder::Shell => return Offer::Given,
        Feeder::Launcher => PATIENCE,
        _ => Duration::ZERO,
    };
    match (feeder, state(patience)) {
        (_, State::Ended) => Offer::Nothing,
        (Feeder::Mixed, _) => Offer::Maybe,
        (Feeder::Group, _) | (Feeder::Inherited, State::Waiting) => Offer::Around,
        (Feeder::Program, State::Waiting) => Offer::Above,
        (Feeder::Shared, State::Waiting) => Offer::Commands,
        (Feeder::Shared | Feeder::Program, State::Silent) => Offer::Nothing,
        (_, State::Silent) => Offer::Silent,
        (_, State::Waiting) => Offer::Given,
    }
}

fn decide(
    feeder: Feeder,
    asks_for_directory: bool,
    state: impl FnOnce(Duration) -> State,
) -> Source {
    if matches!(feeder, Feeder::Shared | Feeder::Program) || asks_for_directory {
        return Source::Directory(match state(Duration::ZERO) {
            State::Ended => None,
            State::Silent
                if asks_for_directory
                    && !matches!(feeder, Feeder::Shell | Feeder::Group | Feeder::Mixed) =>
            {
                None
            }
            State::Silent => Some(Unread::Silent),
            State::Waiting => Some(Unread::Waiting),
        });
    }
    match feeder {
        Feeder::Shell => return Source::Stdin,
        Feeder::Group | Feeder::Mixed => return Source::Unclear,
        Feeder::Inherited => {
            return match state(Duration::ZERO) {
                State::Waiting => Source::Unclear,
                State::Ended => Source::Directory(Some(Unread::Empty)),
                State::Silent => Source::Directory(Some(Unread::Silent)),
            };
        }
        Feeder::Launcher | Feeder::Shared | Feeder::Program => {}
    }
    match state(PATIENCE) {
        State::Waiting => Source::Stdin,
        State::Ended => Source::Directory(Some(Unread::Empty)),
        State::Silent => Source::Directory(Some(Unread::Silent)),
    }
}

fn is_shell(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    SHELLS.contains(&name.trim_start_matches('-'))
}

#[cfg(unix)]
fn reads_commands(args: &[Vec<u8>]) -> bool {
    let mut args = args.iter().skip(1).map(Vec::as_slice);
    while let Some(arg) = args.next() {
        match arg {
            b"--rcfile" | b"--init-file" => {
                args.next();
            }
            b"-" | b"--" => return args.next().is_none(),
            [b'-', b'-', ..] => {}
            [b'-' | b'+', letters @ ..] => {
                if arg[0] == b'-' && letters.contains(&b'c') {
                    return false;
                }
                if arg[0] == b'-' && letters.contains(&b's') {
                    return true;
                }
                if matches!(letters.last(), Some(b'o' | b'O')) {
                    args.next();
                }
            }
            _ => return false,
        }
    }
    true
}

#[cfg(unix)]
mod sys {
    use std::fs::{File, Metadata};
    use std::mem::ManuallyDrop;
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::FileTypeExt;

    use super::*;

    pub fn look<T>(
        nothing: T,
        _: T,
        decide: impl FnOnce(Feeder, &dyn Fn(Duration) -> State) -> T,
    ) -> T {
        let stdin = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
        let Ok(metadata) = stdin.metadata() else {
            return nothing;
        };
        let kind = metadata.file_type();
        if metadata.is_file() {
            return decide(feeder(&metadata), &|_| {
                let position = unsafe { libc::lseek(0, 0, libc::SEEK_CUR) };
                if u64::try_from(position).is_ok_and(|position| position >= metadata.len()) {
                    State::Ended
                } else {
                    State::Waiting
                }
            });
        }
        if !kind.is_fifo() && !kind.is_socket() {
            return nothing;
        }
        decide(feeder(&metadata), &state)
    }

    fn state(patience: Duration) -> State {
        let mut poll = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = patience.as_millis() as i32;
        if unsafe { libc::poll(&mut poll, 1, wait) } < 1 {
            return State::Silent;
        }
        let mut bytes: libc::c_int = 0;
        let is_known = unsafe { libc::ioctl(0, libc::FIONREAD as _, &mut bytes) } == 0;
        if is_known && bytes == 0 {
            State::Ended
        } else {
            State::Waiting
        }
    }

    enum Stdin {
        Same,
        Other,
        Unknown,
    }

    struct Readable {
        number: i32,
        is_device: bool,
        ends_with_exec: bool,
        pipe: Option<u64>,
    }

    struct Process {
        pid: i32,
        parent: i32,
        name: String,
        args: Vec<Vec<u8>>,
    }

    impl Process {
        fn find(pid: i32) -> Option<Self> {
            let (name, parent) = process(pid)?;
            let args = arguments(pid);
            Some(Self {
                pid,
                parent,
                name,
                args,
            })
        }

        fn is_shell(&self) -> bool {
            is_shell(&self.name) || is_shell(&self.program())
        }

        fn is(&self, name: &str) -> bool {
            self.name == name || self.program().trim_start_matches('-') == name
        }

        fn program(&self) -> String {
            let path = self.args.first().map(|path| String::from_utf8_lossy(path));
            let path = path.unwrap_or_default();
            path.rsplit('/').next().unwrap_or_default().to_owned()
        }
    }

    fn feeder(own: &Metadata) -> Feeder {
        let mut pid = unsafe { libc::getppid() };
        let mut shell: Option<Process> = None;
        for _ in 0..MAX_ANCESTORS {
            let Some(process) = Process::find(pid) else {
                return match shell {
                    Some(shell) if reads_commands(&shell.args) => Feeder::Shared,
                    Some(_) => Feeder::Inherited,
                    None => Feeder::Launcher,
                };
            };
            if let Some(shell) = &shell
                && shell.args != process.args
                && reads_commands(&shell.args)
            {
                return Feeder::Shared;
            }
            match stdin_of(pid, own) {
                Stdin::Same => {
                    pid = process.parent;
                    if process.is_shell() {
                        if has_put_aside_input(&process, own) && !is_idle(&process, own) {
                            let forks_first = ["bash", "zsh", "fish"];
                            let is_sure = forks_first.iter().any(|name| process.is(name));
                            return match shell.is_some() || is_sure {
                                true => Feeder::Group,
                                false => Feeder::Mixed,
                            };
                        }
                        shell = Some(process);
                    } else if !WRAPPERS.contains(&process.name.as_str()) {
                        return Feeder::Program;
                    }
                }
                Stdin::Other if process.is_shell() => {
                    return shell.map_or(Feeder::Shell, |_| Feeder::Group);
                }
                Stdin::Other | Stdin::Unknown => {
                    return match shell {
                        Some(shell) if feeds(shell.pid) => Feeder::Group,
                        Some(_) => Feeder::Inherited,
                        None => Feeder::Launcher,
                    };
                }
            }
        }
        Feeder::Shared
    }

    fn has_put_aside_input(shell: &Process, own: &Metadata) -> bool {
        if !own.file_type().is_fifo() && !own.is_file() {
            return false;
        }
        let is_inherited = |number: i32| unsafe { libc::fcntl(number, libc::F_GETFD) != -1 };
        let mut found = readable(shell.pid);
        found.retain(|one| one.number >= 10 && one.number != 255 && !is_inherited(one.number));
        found.sort_by_key(|one| one.number);
        if shell.is("zsh") && found.first().is_some_and(|one| one.is_device) {
            found.remove(0);
        }
        if shell.is("bash") {
            found.retain(|one| one.ends_with_exec);
        }
        let written: Vec<u64> = children(shell.pid).into_iter().filter_map(output).collect();
        let is_written = |one: &Readable| one.pipe.is_some_and(|pipe| written.contains(&pipe));
        found.iter().any(|one| !is_written(one))
    }

    fn is_idle(shell: &Process, own: &Metadata) -> bool {
        own.file_type().is_fifo()
            && state(Duration::ZERO) == State::Silent
            && !feeds(shell.pid)
            && !feeds(shell.parent)
    }

    fn feeds(shell: i32) -> bool {
        let Some(own) = input() else {
            return false;
        };
        let children = children(shell).into_iter();
        children.filter_map(output).any(|pipe| pipe == own)
    }

    #[cfg(not(target_os = "macos"))]
    fn process(pid: i32) -> Option<(String, i32)> {
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        let stat = String::from_utf8_lossy(&stat);
        let (start, rest) = stat.rsplit_once(')')?;
        let (_, name) = start.split_once('(')?;
        let parent = rest.split_whitespace().nth(1)?.parse().ok()?;
        Some((name.to_owned(), parent))
    }

    #[cfg(not(target_os = "macos"))]
    fn arguments(pid: i32) -> Vec<Vec<u8>> {
        let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let line = line.strip_suffix(b"\0").unwrap_or(&line);
        if line.is_empty() {
            return Vec::new();
        }
        line.split(|byte| *byte == 0).map(<[u8]>::to_vec).collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn children(pid: i32) -> Vec<i32> {
        let list = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"));
        let list = list.unwrap_or_default();
        let pids = list.split_whitespace();
        pids.filter_map(|pid| pid.parse().ok()).collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn readable(pid: i32) -> Vec<Readable> {
        let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            return Vec::new();
        };
        let found = entries.filter_map(|entry| {
            let entry = entry.ok()?;
            let number: i32 = entry.file_name().to_str()?.parse().ok()?;
            let metadata = std::fs::metadata(entry.path()).ok()?;
            let info = std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{number}")).ok()?;
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
            let flags = i32::from_str_radix(flags.trim(), 8).ok()?;
            let is_readable = flags & libc::O_ACCMODE != libc::O_WRONLY;
            (is_readable && !metadata.is_file()).then(|| Readable {
                number,
                is_device: metadata.file_type().is_char_device(),
                ends_with_exec: flags & libc::O_CLOEXEC != 0,
                pipe: pipe(&metadata),
            })
        });
        found.collect()
    }

    #[cfg(not(target_os = "macos"))]
    fn pipe(metadata: &Metadata) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;

        metadata.file_type().is_fifo().then(|| metadata.ino())
    }

    #[cfg(not(target_os = "macos"))]
    fn input() -> Option<u64> {
        pipe(&std::fs::metadata("/proc/self/fd/0").ok()?)
    }

    #[cfg(not(target_os = "macos"))]
    fn output(pid: i32) -> Option<u64> {
        pipe(&std::fs::metadata(format!("/proc/{pid}/fd/1")).ok()?)
    }

    #[cfg(not(target_os = "macos"))]
    fn stdin_of(pid: i32, own: &Metadata) -> Stdin {
        use std::os::unix::fs::MetadataExt;

        match std::fs::metadata(format!("/proc/{pid}/fd/0")) {
            Ok(its) if (its.dev(), its.ino()) == (own.dev(), own.ino()) => Stdin::Same,
            Ok(_) => Stdin::Other,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Stdin::Other,
            Err(_) => Stdin::Unknown,
        }
    }

    #[cfg(target_os = "macos")]
    fn process(pid: i32) -> Option<(String, i32)> {
        let info = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let size = size_of::<libc::proc_bsdinfo>() as i32;
            let target = (&raw mut info).cast();
            let length = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, target, size);
            (length == size).then_some(info)
        }?;
        let name = info.pbi_comm.iter().map(|byte| *byte as u8);
        let name: Vec<u8> = name.take_while(|byte| *byte != 0).collect();
        let name = String::from_utf8_lossy(&name).into_owned();
        Some((name, i32::try_from(info.pbi_ppid).ok()?))
    }

    #[cfg(target_os = "macos")]
    fn arguments(pid: i32) -> Vec<Vec<u8>> {
        let ask = |name: &mut [libc::c_int], target: *mut libc::c_void, size: &mut usize| {
            let count = name.len() as libc::c_uint;
            let result = unsafe {
                libc::sysctl(
                    name.as_mut_ptr(),
                    count,
                    target,
                    size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            result == 0
        };
        let mut limit: libc::c_int = 0;
        let mut size = size_of::<libc::c_int>();
        let mut name = [libc::CTL_KERN, libc::KERN_ARGMAX];
        if !ask(&mut name, (&raw mut limit).cast(), &mut size) {
            return Vec::new();
        }
        let mut buffer = vec![0_u8; usize::try_from(limit).unwrap_or_default()];
        let mut size = buffer.len();
        let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        if !ask(&mut name, buffer.as_mut_ptr().cast(), &mut size) {
            return Vec::new();
        }
        buffer.truncate(size);
        let Some((count, rest)) = buffer.split_first_chunk() else {
            return Vec::new();
        };
        let count = usize::try_from(i32::from_ne_bytes(*count)).unwrap_or_default();
        let path = rest
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(rest.len());
        let rest = &rest[path..];
        let start = rest.iter().position(|byte| *byte != 0);
        let rest = &rest[start.unwrap_or(rest.len())..];
        let args = rest.split(|byte| *byte == 0).take(count);
        args.map(<[u8]>::to_vec).collect()
    }

    #[cfg(target_os = "macos")]
    fn children(pid: i32) -> Vec<i32> {
        let mut pids = [0_i32; 512];
        let size = size_of_val(&pids) as i32;
        let count = unsafe { libc::proc_listchildpids(pid, pids.as_mut_ptr().cast(), size) };
        let count = usize::try_from(count).unwrap_or_default();
        let found = pids.iter().take(count);
        found.copied().filter(|pid| *pid > 0).collect()
    }

    #[cfg(target_os = "macos")]
    fn readable(pid: i32) -> Vec<Readable> {
        const LIST: i32 = 1;
        const READ: u32 = 1;
        const ENDS_WITH_EXEC: u32 = 2;
        const SOCKET_TYPE: i32 = 2;
        let mut list = [[0_i32; 2]; 1024];
        let size = size_of_val(&list) as i32;
        let length = unsafe { libc::proc_pidinfo(pid, LIST, 0, list.as_mut_ptr().cast(), size) };
        let count = usize::try_from(length).unwrap_or_default() / size_of::<[i32; 2]>();
        let found = list.iter().take(count).filter_map(|[number, kind]| {
            let flavor = match *kind {
                VNODE => VNODE,
                SOCKET_TYPE => SOCKET,
                PIPE => PIPE,
                _ => return None,
            };
            let info = descriptor(pid, *number, flavor).ok()?;
            let flags = u32::from_ne_bytes(info.first_chunk().copied()?);
            let status = u32::from_ne_bytes(info[4..].first_chunk().copied()?);
            let mode = u16::from_ne_bytes(info[28..].first_chunk().copied()?);
            let mode = mode & libc::S_IFMT;
            let is_file = flavor == VNODE && mode == libc::S_IFREG;
            let is_device = flavor == VNODE && mode == libc::S_IFCHR;
            (flags & READ != 0 && !is_file).then(|| Readable {
                number: *number,
                is_device,
                ends_with_exec: status & ENDS_WITH_EXEC != 0,
                pipe: (flavor == PIPE).then(|| self::number(&info, IDENTITY)),
            })
        });
        found.collect()
    }

    #[cfg(target_os = "macos")]
    const IDENTITY: usize = 24 + 136;
    #[cfg(target_os = "macos")]
    const VNODE: i32 = 1;
    #[cfg(target_os = "macos")]
    const SOCKET: i32 = 3;
    #[cfg(target_os = "macos")]
    const PIPE: i32 = 6;

    #[cfg(target_os = "macos")]
    fn descriptor(pid: i32, fd: i32, flavor: i32) -> io::Result<[u8; 2048]> {
        let mut buffer = [0_u8; 2048];
        let size = buffer.len() as i32;
        let length =
            unsafe { libc::proc_pidfdinfo(pid, fd, flavor, buffer.as_mut_ptr().cast(), size) };
        if length <= 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(buffer)
    }

    #[cfg(target_os = "macos")]
    fn number(buffer: &[u8], at: usize) -> u64 {
        let bytes = buffer[at..].first_chunk().copied();
        u64::from_ne_bytes(bytes.unwrap_or_default())
    }

    #[cfg(target_os = "macos")]
    fn input() -> Option<u64> {
        let info = descriptor(unsafe { libc::getpid() }, 0, PIPE).ok()?;
        Some(number(&info, IDENTITY)).filter(|end| *end != 0)
    }

    #[cfg(target_os = "macos")]
    fn output(pid: i32) -> Option<u64> {
        let info = descriptor(pid, 1, PIPE).ok()?;
        Some(number(&info, IDENTITY + 8)).filter(|end| *end != 0)
    }

    #[cfg(target_os = "macos")]
    fn stdin_of(pid: i32, own: &Metadata) -> Stdin {
        let kind = own.file_type();
        let flavor = if kind.is_fifo() {
            PIPE
        } else if kind.is_socket() {
            SOCKET
        } else {
            VNODE
        };
        let identity = |pid: i32| -> io::Result<(u32, u64)> {
            let buffer = descriptor(pid, 0, flavor)?;
            Ok(match flavor {
                VNODE => (number(&buffer, 24) as u32, number(&buffer, 32)),
                _ => (0, number(&buffer, IDENTITY)),
            })
        };
        let Ok(own) = identity(unsafe { libc::getpid() }) else {
            return Stdin::Unknown;
        };
        match identity(pid) {
            Ok(its) if its == own => Stdin::Same,
            Ok(_) => Stdin::Other,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EBADF | libc::ENOTSUP)) => {
                Stdin::Other
            }
            Err(_) => Stdin::Unknown,
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::collections::HashMap;
    use std::ptr::null_mut;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_CURRENT, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileSizeEx, GetFileType, SetFilePointerEx,
    };
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, PeekNamedPipe};

    use super::*;

    const STEP: Duration = Duration::from_millis(10);

    pub fn look<T: Send + 'static>(
        nothing: T,
        no_answer: T,
        decide: impl FnOnce(Feeder, &dyn Fn(Duration) -> State) -> T + Send + 'static,
    ) -> T {
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || sender.send(examine(nothing, decide)));
        answer.recv_timeout(4 * PATIENCE).unwrap_or(no_answer)
    }

    fn examine<T>(nothing: T, decide: impl FnOnce(Feeder, &dyn Fn(Duration) -> State) -> T) -> T {
        let stdin = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if stdin.is_null() || stdin == INVALID_HANDLE_VALUE {
            return nothing;
        }
        match unsafe { GetFileType(stdin) } {
            FILE_TYPE_DISK => decide(Feeder::Launcher, &|_| rest_of(stdin)),
            FILE_TYPE_PIPE if !io::stdin().is_terminal() => {
                decide(feeder(stdin), &|patience| state(stdin, patience))
            }
            _ => nothing,
        }
    }

    fn rest_of(file: HANDLE) -> State {
        let (mut size, mut position) = (0, 0);
        let is_known = unsafe {
            GetFileSizeEx(file, &mut size) != 0
                && SetFilePointerEx(file, 0, &mut position, FILE_CURRENT) != 0
        };
        if is_known && position >= size {
            State::Ended
        } else {
            State::Waiting
        }
    }

    fn state(pipe: HANDLE, patience: Duration) -> State {
        let end = Instant::now() + patience;
        loop {
            let mut bytes = 0;
            let is_open = unsafe {
                PeekNamedPipe(pipe, null_mut(), 0, null_mut(), &mut bytes, null_mut()) != 0
            };
            if bytes > 0 {
                return State::Waiting;
            }
            if !is_open && unsafe { GetLastError() } == ERROR_BROKEN_PIPE {
                return State::Ended;
            }
            if Instant::now() >= end {
                return State::Silent;
            }
            thread::sleep(STEP);
        }
    }

    fn feeder(pipe: HANDLE) -> Feeder {
        let mut maker = 0;
        let is_known = unsafe { GetNamedPipeServerProcessId(pipe, &mut maker) } != 0;
        let processes = processes();
        let Some((name, _)) = processes.get(&maker).filter(|_| is_known) else {
            return Feeder::Launcher;
        };
        let parent = processes.get(&std::process::id());
        if is_shell(name) {
            Feeder::Shell
        } else if parent.is_some_and(|(_, parent)| *parent == maker) {
            Feeder::Launcher
        } else {
            Feeder::Program
        }
    }

    fn processes() -> HashMap<u32, (String, u32)> {
        let mut found = HashMap::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut is_there = Process32FirstW(snapshot, &mut entry) != 0;
            while is_there {
                let name = entry.szExeFile.split(|unit| *unit == 0).next();
                let name = String::from_utf16_lossy(name.unwrap_or_default());
                found.insert(entry.th32ProcessID, (name, entry.th32ParentProcessID));
                is_there = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        found
    }
}

pub fn is_typed() -> bool {
    io::stdin().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_meant_for_this_process_is_read() {
        use Source::{Directory, Stdin, Unclear};
        let table = [
            (Feeder::Shell, State::Waiting, Stdin),
            (Feeder::Shell, State::Silent, Stdin),
            (Feeder::Shell, State::Ended, Stdin),
            (Feeder::Launcher, State::Waiting, Stdin),
            (
                Feeder::Launcher,
                State::Silent,
                Directory(Some(Unread::Silent)),
            ),
            (
                Feeder::Launcher,
                State::Ended,
                Directory(Some(Unread::Empty)),
            ),
            (
                Feeder::Shared,
                State::Waiting,
                Directory(Some(Unread::Waiting)),
            ),
            (
                Feeder::Shared,
                State::Silent,
                Directory(Some(Unread::Silent)),
            ),
            (Feeder::Shared, State::Ended, Directory(None)),
            (Feeder::Group, State::Waiting, Unclear),
            (Feeder::Group, State::Silent, Unclear),
            (Feeder::Group, State::Ended, Unclear),
            (Feeder::Inherited, State::Waiting, Unclear),
            (
                Feeder::Inherited,
                State::Silent,
                Directory(Some(Unread::Silent)),
            ),
            (
                Feeder::Inherited,
                State::Ended,
                Directory(Some(Unread::Empty)),
            ),
        ];
        for (feeder, state, expected) in table {
            let found = decide(feeder, false, |_| state);
            assert_eq!(found, expected, "{feeder:?} {state:?}");
            let found = decide(feeder, true, |_| state);
            let unread = match (feeder, state) {
                (_, State::Waiting) => Some(Unread::Waiting),
                (Feeder::Shell | Feeder::Group, State::Silent) => Some(Unread::Silent),
                _ => None,
            };
            assert_eq!(found, Directory(unread), "{feeder:?} {state:?}");
        }
    }

    #[test]
    fn a_command_gets_what_is_surely_for_it() {
        use Offer::{Above, Around, Commands, Given, Maybe, Nothing, Silent};
        for (feeder, waiting, silent, ended) in [
            (Feeder::Shell, Given, Given, Given),
            (Feeder::Launcher, Given, Silent, Nothing),
            (Feeder::Shared, Commands, Nothing, Nothing),
            (Feeder::Program, Above, Nothing, Nothing),
            (Feeder::Group, Around, Around, Nothing),
            (Feeder::Mixed, Maybe, Maybe, Nothing),
            (Feeder::Inherited, Around, Silent, Nothing),
        ] {
            for (state, expected) in [
                (State::Waiting, waiting),
                (State::Silent, silent),
                (State::Ended, ended),
            ] {
                let found = offered(feeder, |_| state);
                assert_eq!(found, expected, "{feeder:?} {state:?}");
            }
        }
    }

    #[test]
    fn shells_are_known_by_the_names_that_systems_give() {
        for name in ["bash", "-zsh", "sh", "cmd.exe", "PowerShell.EXE", "pwsh"] {
            assert!(is_shell(name), "{name}");
        }
        for name in ["node", "python3", "ssh", "bashful", "", "sshd-session"] {
            assert!(!is_shell(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_reads_commands_unless_it_got_some() {
        let reads = |line: &str| {
            let args = line.split(' ').map(|arg| arg.as_bytes().to_vec());
            reads_commands(&args.collect::<Vec<_>>())
        };
        for line in [
            "bash",
            "-zsh",
            "bash -s",
            "bash -s -- a b",
            "sh -e -",
            "bash -eo pipefail",
            "bash --norc --rcfile file -i",
            "bash +o posix -x",
        ] {
            assert!(reads(line), "{line}");
        }
        for line in [
            "bash -c x",
            "bash -lc x",
            "bash -eo pipefail -c x",
            "sh script.sh",
            "bash -x script.sh -s",
            "bash -o pipefail script.sh",
            "bash -- script.sh",
        ] {
            assert!(!reads(line), "{line}");
        }
    }
}
