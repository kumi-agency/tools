use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::backend::Direction;

#[derive(Parser)]
#[command(
    about = "Look at and operate apps on the desktop, iOS simulators and Android, and let a person accept or reject the result"
)]
#[command(version, disable_help_subcommand = true, arg_required_else_help = true)]
pub struct Cli {
    #[arg(help = "Print the result as one JSON object")]
    #[arg(long, global = true)]
    pub json: bool,

    #[arg(help = "Session to use instead of the own one")]
    #[arg(long, global = true, value_name = "ID")]
    pub session: Option<String>,

    #[arg(help = "Characters to print of a screen [default: 6000]")]
    #[arg(long, global = true, value_name = "N")]
    pub max_chars: Option<NonZeroUsize>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "List windows of the desktop, iOS simulators and Android devices")]
    Targets,

    #[command(about = "Choose what this session looks at and operates")]
    Use {
        #[arg(
            help = "An ID of 'aui targets', or the name of an app or device if only one target has it"
        )]
        #[arg(value_name = "TARGET")]
        target: String,
    },

    #[command(about = "Show the target, open handoffs, and whether the programs below are ready")]
    Status,

    #[command(about = "Print the controls and texts of the target, with a number for each control")]
    View {
        #[arg(help = "Only lines with this text, in upper or lower case")]
        #[arg(long, value_name = "TEXT")]
        find: Option<String>,

        #[arg(help = "Also what is scrolled out of sight")]
        #[arg(long)]
        all: bool,
    },

    #[command(about = "Click or tap a control")]
    Click {
        #[arg(help = "Number of the control in the latest output, as in e4")]
        #[arg(value_name = "REF", value_parser = parse_ref)]
        control: u32,

        #[arg(help = HEADED)]
        #[arg(long)]
        headed: bool,
    },

    #[command(about = "Write text into a field")]
    Type {
        #[arg(help = "Number of the field in the latest output, as in e2")]
        #[arg(value_name = "REF", value_parser = parse_ref)]
        control: u32,

        #[arg(help = "The text; '-' reads it from standard input")]
        #[arg(allow_hyphen_values = true)]
        text: String,

        #[arg(help = "Replace what is in the field")]
        #[arg(long)]
        clear: bool,

        #[arg(help = HEADED)]
        #[arg(long)]
        headed: bool,
    },

    #[command(about = "Press a key or a button of a device")]
    Key {
        #[arg(
            help = "Such as return, escape, tab, delete, up or cmd+s; on iOS also home and lock; on Android only home, back, lock and recents"
        )]
        key: String,

        #[arg(help = HEADED)]
        #[arg(long)]
        headed: bool,
    },

    #[command(about = "Scroll to see more in a direction")]
    Scroll {
        #[arg(help = "Where to look: 'down' shows what is further down")]
        direction: Direction,

        #[arg(
            help = "Number of the control to scroll, as in e4; only on a device it can be left out"
        )]
        #[arg(value_name = "REF", value_parser = parse_ref)]
        control: Option<u32>,

        #[arg(
            help = "How far: units on the desktop [default: 3], swipes on a device [default: 1]"
        )]
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=50))]
        amount: Option<u32>,

        #[arg(help = HEADED)]
        #[arg(long)]
        headed: bool,
    },

    #[command(about = "Write a picture of the target to a PNG file")]
    Screen {
        #[arg(help = "The file to write, as in shot.png")]
        path: PathBuf,
    },

    #[command(about = "Ask a person to try the target and to accept or reject it")]
    Handoff {
        #[arg(help = "What to check, in the language of the person")]
        message: String,

        #[arg(help = "How long the question stands, as in 30m or 24h")]
        #[arg(long, value_name = "TIME", default_value = "24h", value_parser = parse_time)]
        expires: Duration,

        #[arg(help = "Show no dialog; the person answers in a terminal")]
        #[arg(long)]
        no_dialog: bool,
    },

    #[command(about = "Wait for the answer of a person")]
    Wait {
        #[arg(help = "ID of the handoff [default: the latest one of the target]")]
        id: Option<String>,

        #[arg(help = "How long to wait, as in 30s or 10m")]
        #[arg(long, value_name = "TIME", default_value = "110s", value_parser = parse_time)]
        timeout: Duration,
    },

    #[command(about = "For a person, in a terminal: accept what was asked about")]
    #[command(override_usage = "aui pass [OPTIONS] [ID] [COMMENT]")]
    Pass {
        #[arg(help = "ID of the handoff, which only several open ones need, and a comment")]
        #[arg(value_name = "ID or COMMENT", num_args = 0..=2)]
        args: Vec<String>,
    },

    #[command(about = "For a person, in a terminal: reject what was asked about")]
    #[command(override_usage = "aui reject [OPTIONS] [ID] [COMMENT]")]
    Reject {
        #[arg(help = "ID of the handoff, which only several open ones need, and what is wrong")]
        #[arg(value_name = "ID or COMMENT", num_args = 0..=2)]
        args: Vec<String>,
    },

    #[command(about = "Take back a handoff that has no answer yet")]
    Cancel {
        #[arg(help = "ID of the handoff")]
        id: String,
    },

    #[command(about = "Print the skill of a command, which tells an agent how to use it")]
    #[command(alias = "help")]
    Skills {
        #[arg(help = "Name of a command [default: the skill of aui as a whole]")]
        command: Option<String>,
    },

    #[command(hide = true)]
    AskPerson { id: String },
}

const HEADED: &str = "On the desktop, let the window come to the front and use the real pointer and keyboard; only if the user has said so. Devices do not need it";

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Targets => "targets",
            Self::Use { .. } => "use",
            Self::Status => "status",
            Self::View { .. } => "view",
            Self::Click { .. } => "click",
            Self::Type { .. } => "type",
            Self::Key { .. } => "key",
            Self::Scroll { .. } => "scroll",
            Self::Screen { .. } => "screen",
            Self::Handoff { .. } => "handoff",
            Self::Wait { .. } => "wait",
            Self::Pass { .. } => "pass",
            Self::Reject { .. } => "reject",
            Self::Cancel { .. } => "cancel",
            Self::Skills { .. } => "skills",
            Self::AskPerson { .. } => "ask-person",
        }
    }
}

fn parse_ref(text: &str) -> Result<u32, String> {
    let number = text.strip_prefix('e').unwrap_or(text).parse();
    number.map_err(|_| "a control is e and its number, as in e4".to_owned())
}

fn parse_time(text: &str) -> Result<Duration, String> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => 0,
    };
    let number: u64 = number.parse().unwrap_or(0);
    match number.checked_mul(seconds) {
        Some(seconds @ 1..=2_592_000) => Ok(Duration::from_secs(seconds)),
        _ => Err("a time is a number with s, m, h or d, as in 110s, and 30d at most".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_need_a_unit() {
        assert_eq!(parse_time("110s"), Ok(Duration::from_secs(110)));
        assert_eq!(parse_time("24h"), Ok(Duration::from_secs(86_400)));
        for wrong in ["", "5", "0s", "s", "1.5h", "99999d", "5 m"] {
            assert!(parse_time(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_control_is_its_number() {
        assert_eq!(parse_ref("e12"), Ok(12));
        assert!(parse_ref("Save").is_err());
        assert!(parse_ref("@9").is_err());
    }
}
