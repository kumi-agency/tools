use std::process::{Child, Command, ExitStatus};

#[cfg(unix)]
pub fn prepare(_command: &mut Command) {}

#[cfg(unix)]
pub fn send(child: &Child) {
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
}

#[cfg(unix)]
pub fn has_ended(status: ExitStatus) -> bool {
    std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGTERM)
}

#[cfg(windows)]
pub fn prepare(command: &mut Command) {
    use windows_sys::Win32::System::{Console::AllocConsole, Threading::CREATE_NEW_PROCESS_GROUP};

    unsafe { AllocConsole() };
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NEW_PROCESS_GROUP);
}

#[cfg(windows)]
pub fn send(child: &Child) {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};

    assert_ne!(
        unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) },
        0
    );
}

#[cfg(windows)]
pub fn has_ended(status: ExitStatus) -> bool {
    status.code() == Some(windows_sys::Win32::Foundation::STATUS_CONTROL_C_EXIT)
}
