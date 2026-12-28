use std::io;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};

use ash::process::{self, Identity};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::windows::check;

pub fn spawn(command: &mut Command) -> io::Result<Child> {
    process::keep_streams_private();
    process::spawn_apart(command)
}

pub fn stay() -> io::Result<()> {
    process::detach_from_terminal();
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        check(AssignProcessToJobObject(job, GetCurrentProcess()))
    }
}

pub fn end(pid: i32, _is_late: bool) {
    process::kill(Identity::of(pid.cast_unsigned()));
}

pub fn close_output() -> io::Result<()> {
    unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        check(SetStdHandle(STD_OUTPUT_HANDLE, null_mut()))?;
        check(CloseHandle(output))
    }
}
