use ash::cmdline::Script;
use ash::input::{self, Input, WITHOUT};
use ash::model::Error;
use ash::output::Target;

pub fn choose(is_wanted: bool, script: &Script, places: usize) -> Result<Input, Error> {
    if is_wanted {
        return match places {
            1 => Ok(Input::Given),
            _ => Err(Error::usage("--stdin works with one directory only")),
        };
    }
    match Input::of_call(Some(script), places == 1) {
        Input::Given if places > 1 && input::is_empty() => Ok(Input::Nothing),
        Input::Given if places > 1 => Err(Error::usage(format!(
            "an input can only go to one directory, and here are {places}\nuse a call for each, or \
             a file that all of them read, as in: ash run -C a -C b 'python3 - < /tmp/x.py'\n{WITHOUT}"
        ))),
        Input::Unclear => Err(Error::usage(format!(
            "the command reads an input, but the one that is there belongs to a program around this \
             call, or is what its shell reads commands from\nput a heredoc, '<' or '|' at this very \
             call, or pass on what is there with --stdin\n{WITHOUT}"
        ))),
        input => Ok(input),
    }
}

pub fn add_note(input: Input, target: &mut Target) {
    let note = if input == Input::LeftOut {
        "the input of what is around this call, such as a loop, was left alone; --stdin passes it on"
    } else if input.came_late() {
        "an input came only after the start, and the command did not get it; --stdin waits for it"
    } else {
        return;
    };
    target.outcome.notes.push(note.to_owned());
}
