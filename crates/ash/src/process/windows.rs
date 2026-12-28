use std::ffi::{OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io::{self, PipeReader, PipeWriter};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
    ERROR_BROKEN_PIPE, ERROR_SHARING_VIOLATION, FILETIME, GetLastError, HANDLE,
    HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_DELETE_ON_CLOSE,
    FILE_TYPE_PIPE, FileNameInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    GetFileType,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, FreeConsole,
    GenerateConsoleCtrlEvent, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleCP, SetConsoleCtrlHandler, SetConsoleOutputCP,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, OpenJobObjectW, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes,
    INFINITE, OpenEventW, OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_DUP_HANDLE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ, SetEvent,
    TerminateProcess, WaitForSingleObject,
};

use super::{ASK, Args, Exit, Force, Identity, Launch, MARK, Marked, WITNESS, spawn_lock};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtResumeProcess(process: HANDLE) -> i32;
}

#[derive(Default)]
pub struct Group {
    job: Option<OwnedHandle>,
    children: Vec<Child>,
    leader: Option<Identity>,
    spares: Option<bool>,
}

const JOB_OBJECT_QUERY: u32 = 4;
const JOB_OBJECT_TERMINATE: u32 = 8;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn name_of_job(leader: u32) -> Vec<u16> {
    wide(&format!("Global\\ash-group-{leader}"))
}

fn job_of(leader: u32) -> Option<OwnedHandle> {
    let name = name_of_job(leader);
    unsafe {
        let job = OpenJobObjectW(JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE, 0, name.as_ptr());
        (!job.is_null()).then(|| OwnedHandle::from_raw_handle(job))
    }
}

fn pids_in(job: &OwnedHandle) -> Vec<u32> {
    const MAX: usize = 4096;
    let mut list = vec![0_usize; MAX + 1];
    let size = size_of_val(&list[..]) as u32;
    unsafe {
        let to = list.as_mut_ptr().cast::<c_void>();
        QueryInformationJobObject(raw(job), JobObjectBasicProcessIdList, to, size, null_mut());
        let count = *to.cast::<u32>().add(1) as usize;
        list[1..=count.min(MAX)]
            .iter()
            .map(|pid| *pid as u32)
            .collect()
    }
}

fn has_processes(job: &OwnedHandle) -> bool {
    unsafe {
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
        let result = QueryInformationJobObject(
            raw(job),
            JobObjectBasicAccountingInformation,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
            null_mut(),
        );
        result != 0 && info.ActiveProcesses > 0
    }
}

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    handle.as_raw_handle()
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn create_job(leader: u32) -> io::Result<Option<OwnedHandle>> {
    let name = name_of_job(leader);
    let job = unsafe {
        let job = CreateJobObjectW(null(), name.as_ptr());
        let error = GetLastError();
        if job.is_null() {
            return match error {
                ERROR_ACCESS_DENIED => Ok(None),
                _ => Err(io::Error::from_raw_os_error(error as i32)),
            };
        }
        let job = OwnedHandle::from_raw_handle(job);
        if error == ERROR_ALREADY_EXISTS {
            return Ok(None);
        }
        job
    };
    end_with_supervisor(&job, true)?;
    Ok(Some(job))
}

fn end_with_supervisor(job: &OwnedHandle, ends: bool) -> io::Result<()> {
    unsafe {
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        if ends {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        check(SetInformationJobObject(
            raw(job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))
    }
}

fn name_of_origin(group: u32, supervisor: Identity) -> Vec<u16> {
    let Identity { pid, start_time } = supervisor;
    wide(&format!("Global\\ash-from-{group}-{pid}-{start_time}"))
}

fn keep_names(job: &OwnedHandle, group: u32) {
    let name = name_of_origin(group, Identity::own());
    let origin = unsafe {
        let event = CreateEventW(null(), 1, 0, name.as_ptr());
        (!event.is_null()).then(|| OwnedHandle::from_raw_handle(event))
    };
    for pid in pids_in(job) {
        unsafe {
            let process = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
            if process.is_null() {
                continue;
            }
            let process = OwnedHandle::from_raw_handle(process);
            for handle in [Some(job), origin.as_ref()].into_iter().flatten() {
                let (from, mut to) = (GetCurrentProcess(), null_mut());
                let options = DUPLICATE_SAME_ACCESS;
                DuplicateHandle(from, raw(handle), raw(&process), &mut to, 0, 1, options);
            }
        }
    }
}

fn is_batch(program: &Path) -> bool {
    let kind = program.extension();
    kind.is_some_and(|kind| {
        ["bat", "cmd"]
            .iter()
            .any(|one| kind.eq_ignore_ascii_case(one))
    })
}

fn with_arg<'a>(command: &'a mut Command, arg: &OsString) -> &'a mut Command {
    let is_expanded = |text: &&str| text.contains(|c| "*?[]{}()~@'".contains(c));
    match arg.to_str().filter(is_expanded) {
        Some(text) => command.raw_arg(in_quotes(text)),
        None => command.arg(arg),
    }
}

fn in_quotes(text: &str) -> String {
    let mut quoted = String::from("\"");
    let mut slashes = 0;
    for c in text.chars() {
        if c == '"' {
            quoted.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        quoted.push(c);
    }
    quoted.extend(std::iter::repeat_n('\\', slashes));
    quoted.push('"');
    quoted
}

impl Group {
    pub fn new() -> io::Result<Self> {
        Ok(Self::default())
    }

    pub fn spawn(&mut self, launch: Launch) -> io::Result<Waiter> {
        let mut command = Command::new(&launch.program);
        match launch.args {
            Args::List(args) if is_batch(&launch.program) => command.args(args),
            Args::List(args) => args.iter().fold(&mut command, with_arg),
            Args::Raw(line) => command.raw_arg(line),
        };
        command
            .envs(launch.env)
            .current_dir(&launch.dir)
            .stdin(launch.stdin)
            .stdout(launch.stdout)
            .stderr(launch.stderr)
            .creation_flags(CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP);
        let _lock = spawn_lock();
        let mut refused = Vec::new();
        let started = loop {
            let child = command.spawn()?;
            if self.job.is_some() {
                break Ok(child);
            }
            match create_job(child.id()) {
                Ok(None) if refused.len() < 100 => refused.push(child),
                Ok(job) => {
                    self.job = job;
                    break Ok(child);
                }
                Err(error) => {
                    refused.push(child);
                    break Err(error);
                }
            }
        };
        for child in &mut refused {
            let _ = child.kill();
        }
        let mut child = started?;
        let process = child.as_handle().try_clone_to_owned()?;
        let start = || {
            let job = self.job.as_ref();
            let job = job.ok_or_else(|| io::Error::other("no job object can be made"))?;
            unsafe {
                check(AssignProcessToJobObject(raw(job), raw(&process)))?;
                match NtResumeProcess(raw(&process)) {
                    0.. => Ok(()),
                    status => Err(io::Error::other(format!("cannot resume it: {status:#x}"))),
                }
            }
        };
        if let Err(error) = start() {
            let _ = child.kill();
            return Err(error);
        }
        self.leader.get_or_insert_with(|| Identity::of(child.id()));
        self.children.push(child);
        Ok(Waiter { process })
    }

    pub fn identity(&self) -> Option<Identity> {
        self.leader
    }

    pub fn stop(&mut self, force: Force) {
        let Some(job) = &self.job else { return };
        let has_wish = |child: &Child| is_released(child.id());
        let spares = *self
            .spares
            .get_or_insert_with(|| !self.children.iter().any(has_wish));
        if spares && pids_in(job).into_iter().any(is_released) {
            return stop_members(job, |pid| !is_released(pid));
        }
        unsafe {
            match force {
                Force::Ask => {
                    let ask =
                        |child: &Child| GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) != 0;
                    let asked: Vec<bool> = self.children.iter().map(ask).collect();
                    if !asked.is_empty() && !asked.contains(&true) {
                        TerminateJobObject(raw(job), 1);
                    }
                }
                Force::Kill => drop(TerminateJobObject(raw(job), 1)),
            }
        }
    }

    pub fn stop_all(&mut self, force: Force) {
        self.spares = Some(false);
        self.stop(force);
    }

    pub fn has_to_end(&self) -> bool {
        self.job.as_ref().is_some_and(|job| {
            has_processes(job)
                && (self.spares == Some(false)
                    || self
                        .leader
                        .is_some_and(|leader| !to_end_in(job, leader.pid).is_empty()))
        })
    }

    pub fn reap(&mut self) {
        self.children.clear();
        if let Some(job) = &self.job
            && let Some(leader) = self.leader
            && has_processes(job)
        {
            let _ = end_with_supervisor(job, false);
            keep_names(job, leader.pid);
        }
    }

    pub fn holds_output(&self, output: &Output) -> bool {
        let pids = self.job.as_ref().map(pids_in).unwrap_or_default();
        pids.is_empty() || pids.into_iter().any(|pid| output.is_that_of(pid))
    }

    pub fn is_alive(&self) -> bool {
        self.job.as_ref().is_some_and(has_processes)
    }
}

fn stop_members(job: &OwnedHandle, is_chosen: impl Fn(u32) -> bool) {
    for _ in 0..10 {
        let mut chosen = identities(pids_in(job));
        chosen.retain(|process| is_chosen(process.pid));
        if chosen.is_empty() {
            return;
        }
        chosen.into_iter().for_each(kill);
    }
}

pub fn is_named_pipe(_path: &Path) -> bool {
    false
}

pub fn is_plain_script(_error: &io::Error) -> bool {
    false
}

pub struct Waiter {
    process: OwnedHandle,
}

impl Waiter {
    pub fn wait(self) -> Exit {
        let mut code = 1;
        unsafe {
            if WaitForSingleObject(raw(&self.process), INFINITE) == WAIT_OBJECT_0 {
                GetExitCodeProcess(raw(&self.process), &mut code);
            }
        }
        Exit::Code(code as i32)
    }
}

pub fn was_broken_pipe(exit: Exit) -> bool {
    exit == Exit::Code(0xC000_014B_u32 as i32)
}

pub fn end_groups(_leaders: &[Identity], _grace: Duration) {}

pub fn end_group(group: u32, grace: Duration) {
    let Some(job) = job_of(group) else { return };
    let ended = to_end_in(&job, group);
    let is_whole = ended.len() == pids_in(&job).len();
    if is_whole && !grace.is_zero() && ask(group, &ended) {
        let start = Instant::now();
        while has_processes(&job) && start.elapsed() <= grace {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let start = Instant::now();
    while start.elapsed() <= Duration::from_secs(1) {
        if is_whole {
            unsafe { TerminateJobObject(raw(&job), 1) };
        } else {
            stop_members(&job, |pid| is_released(group) || !is_released(pid));
        }
        if to_end_in(&job, group).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ask(group: u32, members: &[Identity]) -> bool {
    let Ok(program) = own_program() else {
        return false;
    };
    let mut command = Command::new(program);
    command.arg(ASK).arg(group.to_string());
    command.args(members.iter().map(|member| member.pid.to_string()));
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let asked = super::spawn(&mut command).and_then(|mut child| child.wait());
    asked.is_ok_and(|status| status.success())
}

pub fn ask_from_console(numbers: &[u32]) -> io::Result<()> {
    let (group, members) = numbers.split_first().ok_or(io::ErrorKind::InvalidInput)?;
    unsafe {
        FreeConsole();
        if !members.iter().any(|member| AttachConsole(*member) != 0) {
            return Err(io::Error::last_os_error());
        }
        check(GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, *group))
    }
}

pub fn to_end(group: u32) -> Vec<Identity> {
    job_of(group).map_or_else(Vec::new, |job| to_end_in(&job, group))
}

fn to_end_in(job: &OwnedHandle, leader: u32) -> Vec<Identity> {
    let mut members = identities(pids_in(job));
    if !is_released(leader) {
        members.retain(|member| !is_released(member.pid));
    }
    members
}

pub fn members(group: u32) -> Vec<Identity> {
    let job = job_of(group);
    job.map_or_else(Vec::new, |job| identities(pids_in(&job)))
}

fn identities(pids: Vec<u32>) -> Vec<Identity> {
    let member = |pid: u32| start_time(pid).map(|start_time| Identity { pid, start_time });
    pids.into_iter().filter_map(member).collect()
}

fn is_released(pid: u32) -> bool {
    environment(pid).is_some_and(|environment| {
        let has = |name: &str| {
            let mut texts = environment.split(|unit| *unit == 0);
            let start: Vec<u16> = name.encode_utf16().chain([u16::from(b'=')]).collect();
            texts.any(|text| text.starts_with(&start))
        };
        has(WITNESS) && !has(MARK)
    })
}

struct Memory {
    process: OwnedHandle,
}

impl Memory {
    const PARAMETERS: usize = 0x20;
    const OUTPUTS: [usize; 2] = [0x28, 0x30];
    const VARIABLES: usize = 0x80;
    const SIZE_OF_VARIABLES: usize = 0x3f0;

    fn of(pid: u32, access: u32) -> Option<Self> {
        const { assert!(size_of::<usize>() == 8) };
        unsafe {
            let access = access | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ;
            let process = OpenProcess(access, 0, pid);
            (!process.is_null()).then(|| Self {
                process: OwnedHandle::from_raw_handle(process),
            })
        }
    }

    fn read<T: Copy>(&self, from: usize, to: &mut [T]) -> Option<()> {
        let (size, to) = (size_of_val(to), to.as_mut_ptr().cast());
        let result = unsafe {
            ReadProcessMemory(raw(&self.process), from as *const _, to, size, null_mut())
        };
        (result != 0).then_some(())
    }

    fn number(&self, from: usize) -> Option<usize> {
        let mut number = [0_usize];
        self.read(from, &mut number)?;
        (number[0] != 0).then_some(number[0])
    }

    fn parameters(&self) -> Option<usize> {
        let about = unsafe {
            let mut about: PROCESS_BASIC_INFORMATION = std::mem::zeroed();
            let status = NtQueryInformationProcess(
                raw(&self.process),
                ProcessBasicInformation,
                (&raw mut about).cast(),
                size_of_val(&about) as u32,
                null_mut(),
            );
            (status >= 0 && !about.PebBaseAddress.is_null()).then_some(about)?
        };
        self.number(about.PebBaseAddress as usize + Self::PARAMETERS)
    }
}

fn environment(pid: u32) -> Option<Vec<u16>> {
    let memory = Memory::of(pid, 0)?;
    let parameters = memory.parameters()?;
    let size = memory.number(parameters + Memory::SIZE_OF_VARIABLES)?;
    let mut text = vec![0_u16; size.min(1 << 20) / 2];
    let from = memory.number(parameters + Memory::VARIABLES)?;
    memory.read(from, &mut text)?;
    Some(text)
}

fn name_of_pipe(pipe: HANDLE) -> Option<Vec<u16>> {
    let mut name = [0_u32; 512];
    let size = size_of_val(&name) as u32;
    let result = unsafe {
        let to = name.as_mut_ptr().cast();
        GetFileInformationByHandleEx(pipe, FileNameInfo, to, size)
    };
    (result != 0 && name[0] > 0).then(|| {
        let units = name[1..]
            .iter()
            .flat_map(|two| [*two as u16, (*two >> 16) as u16]);
        units.take(name[0] as usize / 2).collect()
    })
}

pub struct Output(Vec<Option<Vec<u16>>>);

impl Output {
    pub fn of(pipes: [&PipeWriter; 2]) -> Self {
        Self(pipes.map(|pipe| name_of_pipe(raw(pipe))).into())
    }

    fn is_that_of(&self, pid: u32) -> bool {
        let find = || {
            let memory = Memory::of(pid, PROCESS_DUP_HANDLE)?;
            let parameters = memory.parameters()?;
            let is_same = |place: &usize| {
                let Some(handle) = memory.number(parameters + place) else {
                    return false;
                };
                unsafe {
                    let mut own = null_mut();
                    let (from, to) = (raw(&memory.process), GetCurrentProcess());
                    let handle = handle as HANDLE;
                    let options = DUPLICATE_SAME_ACCESS;
                    if DuplicateHandle(from, handle, to, &mut own, 0, 0, options) == 0 {
                        return false;
                    }
                    let own = OwnedHandle::from_raw_handle(own);
                    GetFileType(raw(&own)) == FILE_TYPE_PIPE
                        && match name_of_pipe(raw(&own)) {
                            None => true,
                            name => self.0.contains(&name) || self.0.contains(&None),
                        }
                }
            };
            Some(Memory::OUTPUTS.iter().any(is_same))
        };
        find().unwrap_or(true)
    }
}

pub fn is_from(_process: Identity, group: u32, supervisor: Identity) -> bool {
    let name = name_of_origin(group, supervisor);
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        !event.is_null() && {
            drop(OwnedHandle::from_raw_handle(event));
            true
        }
    }
}

pub fn marked(_start: &str, _since: Option<Identity>) -> Vec<Marked> {
    Vec::new()
}

pub fn has_mark(_pid: u32, _mark: &str) -> bool {
    false
}

pub fn boot() -> Option<&'static str> {
    None
}

pub fn own_program() -> io::Result<std::path::PathBuf> {
    std::env::current_exe()
}

pub fn is_running(identity: Identity) -> bool {
    start_time(identity.pid).is_some_and(|time| time == identity.start_time)
}

pub fn start_time(pid: u32) -> Option<u64> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(process);
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [created, ended, kernel, user] = &mut times;
        check(GetProcessTimes(raw(&process), created, ended, kernel, user)).ok()?;
        let [created, ended, ..] = times;
        let number =
            |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        (number(ended) == 0).then_some(number(created))
    }
}

pub fn private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
}

pub fn unnamed_file(path: &Path, content: &[u8]) -> io::Result<File> {
    use std::io::{Seek, Write};

    let _ = std::fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    let mut file = options.custom_flags(FILE_FLAG_DELETE_ON_CLOSE).open(path)?;
    file.write_all(content)?;
    file.rewind()?;
    Ok(file)
}

pub type FileId = (u64, u64, u64);

pub fn folder_id(path: &Path) -> Option<FileId> {
    let mut options = OpenOptions::new();
    options
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    file_id(&options.open(path).ok()?)
}

pub fn file_id(file: &File) -> Option<FileId> {
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        check(GetFileInformationByHandle(raw(file), &mut info)).ok()?;
        info
    };
    let both = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    Some((
        u64::from(info.dwVolumeSerialNumber),
        both(info.nFileIndexHigh, info.nFileIndexLow),
        0,
    ))
}

pub fn is_same_file(file: &File, path: &Path) -> bool {
    file_id(file).is_some_and(|id| folder_id(path) == Some(id))
}

pub fn is_hung_up(pipe: &File) -> bool {
    unsafe {
        let there = PeekNamedPipe(raw(pipe), null_mut(), 0, null_mut(), null_mut(), null_mut());
        there == 0 && GetLastError() == ERROR_BROKEN_PIPE
    }
}

pub fn spawn_apart(command: &mut Command) -> io::Result<Child> {
    let flags = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
    let _lock = spawn_lock();
    match command
        .creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
    {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            command.creation_flags(flags).spawn()
        }
        result => result,
    }
}

pub fn null_device() -> &'static Path {
    Path::new("NUL")
}

pub fn pipe() -> io::Result<(PipeReader, PipeWriter)> {
    io::pipe()
}

pub fn own_streams() -> io::Result<(File, File)> {
    let from = io::stdin().as_handle().try_clone_to_owned()?;
    let to = io::stdout().as_handle().try_clone_to_owned()?;
    Ok((from.into(), to.into()))
}

pub fn stderr_as_stdin() -> io::Result<Stdio> {
    Ok(io::stderr().as_handle().try_clone_to_owned()?.into())
}

pub fn keep_streams_private() {
    for name in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            let handle = GetStdHandle(name);
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

pub fn adopt_orphans() {}

pub fn detach_from_terminal() {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let _ = std::env::set_current_dir(root);
    }
    const UTF_8: u32 = 65001;
    unsafe {
        SetConsoleCP(UTF_8);
        SetConsoleOutputCP(UTF_8);
    }
}

pub fn signal_name(signal: i32) -> String {
    format!("signal {signal}")
}

const INTERRUPT: i32 = 2;
const HANG_UP: i32 = 1;

pub const STOP_SIGNALS: [i32; 3] = [INTERRUPT, 15, HANG_UP];
pub const STOP_ALL: i32 = 15;
pub const STOP_SOME: i32 = 10;

static NOTES: OnceLock<PipeWriter> = OnceLock::new();

fn name_of_signal(to: Identity, signal: i32) -> Vec<u16> {
    let Identity { pid, start_time } = to;
    wide(&format!("Global\\ash-signal-{pid}-{start_time}-{signal}"))
}

pub fn watch_signals(signals: &[i32], _may_ignore: bool) -> io::Result<PipeReader> {
    use std::io::Write;
    let (notes, to) = pipe()?;
    if signals.contains(&INTERRUPT) {
        let _ = NOTES.set(to.try_clone()?);
        unsafe { SetConsoleCtrlHandler(Some(handle), 1) };
    }
    for signal in [STOP_ALL, STOP_SOME] {
        if !signals.contains(&signal) {
            continue;
        }
        let name = name_of_signal(Identity::own(), signal);
        let event = unsafe {
            let event = CreateEventW(null(), 0, 0, name.as_ptr());
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(event)
        };
        let mut to = to.try_clone()?;
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(raw(&event), INFINITE) } == WAIT_OBJECT_0 {
                if to.write_all(&[signal as u8]).is_err() {
                    return;
                }
            }
        });
    }
    Ok(notes)
}

unsafe extern "system" fn handle(event: u32) -> i32 {
    use std::io::Write;

    let signal = match event {
        CTRL_C_EVENT | CTRL_BREAK_EVENT => INTERRUPT,
        CTRL_CLOSE_EVENT => HANG_UP,
        _ => STOP_ALL,
    };
    if let Some(mut to) = NOTES.get() {
        let _ = to.write_all(&[signal as u8]);
    }
    if event == CTRL_CLOSE_EVENT {
        std::thread::sleep(Duration::from_secs(4));
    }
    1
}

pub fn stop_watching(_signals: &[i32]) {
    unsafe { SetConsoleCtrlHandler(Some(handle), 0) };
}

pub fn kill(process: Identity) {
    unsafe {
        let open = OpenProcess(PROCESS_TERMINATE, 0, process.pid);
        if open.is_null() {
            return;
        }
        let open = OwnedHandle::from_raw_handle(open);
        if is_running(process) {
            TerminateProcess(raw(&open), 1);
        }
    }
}

pub fn signal(to: Identity, signal: i32) -> bool {
    let name = name_of_signal(to, signal);
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        !event.is_null() && SetEvent(raw(&OwnedHandle::from_raw_handle(event))) != 0
    }
}

fn is_in_use(error: &io::Error) -> bool {
    let code = error.raw_os_error().map(|code| code as u32);
    matches!(code, Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION))
}

pub fn patiently<T>(act: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match act() {
            Err(error) if is_in_use(&error) && start.elapsed() < Duration::from_secs(1) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            result => return result,
        }
    }
}

pub fn is_going(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || is_in_use(error)
}
