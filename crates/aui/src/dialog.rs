use std::env;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::backend;
use crate::failure::Failure;
use crate::handoff::{self, Handoff, State};
use crate::screen::quoted;

const SCRIPT: &str = r#"on run argv
activate
set theReply to display dialog (item 1 of argv) with title (item 2 of argv) default answer "" buttons {"Later", "Reject", "Pass"}
return (button returned of theReply) & linefeed & (text returned of theReply)
end run"#;
const POLL: Duration = Duration::from_millis(300);
const NO_DIALOG: &str = "AUI_NO_DIALOG";

pub fn is_possible() -> bool {
    cfg!(target_os = "macos") && env::var_os(NO_DIALOG).is_none_or(|value| value.is_empty())
}

pub fn start(handoff: &Handoff) -> bool {
    let Ok(own) = env::current_exe() else {
        return false;
    };
    let mut command = Command::new(own);
    command.args(["ask-person", &handoff.id]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command.spawn().is_ok()
}

pub fn run(id: &str) -> Result<(), Failure> {
    let handoff = handoff::get(id)?;
    if let Ok(backend) = backend::of(&handoff.target) {
        let _ = backend.show_to_person(&handoff.target);
    }
    let about = match handoff.target.title.is_empty() {
        true => handoff.target.name.clone(),
        false => format!("{} {}", handoff.target.name, quoted(&handoff.target.title)),
    };
    let text = format!(
        "{}\n\n{about}\n\nTry it out first if you like; this window can stay open. What you write below goes back with your answer.",
        handoff.message
    );
    let title = format!("aui {id}");
    let child = Command::new("/usr/bin/osascript")
        .args(["-e", SCRIPT, "--", &text, &title])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = child.map_err(crate::failure::io("show a dialog"))?;
    while let Ok(None) = child.try_wait() {
        if handoff::get(id)?.state != State::Waiting {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        thread::sleep(POLL);
    }
    let output = child
        .wait_with_output()
        .map_err(crate::failure::io("read the dialog"))?;
    let said = String::from_utf8_lossy(&output.stdout);
    if let Some((state, comment)) = answer(&said) {
        handoff::close(id, state, Some(comment), "dialog")?;
    }
    Ok(())
}

fn answer(said: &str) -> Option<(State, String)> {
    let (button, comment) = said.split_once('\n').unwrap_or((said, ""));
    let state = match button.trim() {
        "Pass" => State::Passed,
        "Reject" => State::Rejected,
        _ => return None,
    };
    Some((state, comment.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_press_of_pass_or_reject_answers() {
        let passed = Some((State::Passed, String::new()));
        assert_eq!(answer("Pass\n\n"), passed);
        let rejected = Some((State::Rejected, "按钮被遮挡\n一半".to_owned()));
        assert_eq!(answer("Reject\n按钮被遮挡\n一半\n"), rejected);
        assert_eq!(answer("Later\nPass\n"), None);
        assert_eq!(answer(""), None);
    }
}
