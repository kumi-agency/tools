use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use ard::config::{Overrides, parse_limit};
use clap::Parser;

fn parse_run(text: &str) -> Result<u64, String> {
    let number = text.strip_prefix('#').unwrap_or(text).parse();
    number.map_err(|_| "it is no number of a run, such as 12".to_owned())
}

#[derive(Parser)]
#[command(
    about = "Agent handover: show where the work stands, and keep what would have to be found out again"
)]
#[command(version, disable_help_subcommand = true)]
pub struct Cli {
    #[arg(
        help = "Do this in another directory: 'aho -C DIR'. '-C' comes before the command, and every path is one from DIR"
    )]
    #[arg(short = 'C', value_name = "DIR")]
    directory: Option<PathBuf>,

    #[arg(help = "Print the result as one JSON object")]
    #[arg(long, global = true)]
    pub json: bool,

    #[arg(
        help = "Characters to print [default: 6000 for 'aho', else ARD_MAX_CHARS or 12000]; what was written by hand is never left out"
    )]
    #[arg(long, global = true, value_name = "N", value_parser = parse_limit)]
    pub max_chars: Option<NonZeroUsize>,

    #[arg(
        help = "Session to use instead of the own one; for 'aho notes', it can be given more than once"
    )]
    #[arg(long = "session", global = true, value_name = "ID")]
    pub sessions: Vec<String>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(clap::Subcommand)]
pub enum Command {
    #[command(about = "Keep an entry, or a note about code")]
    #[command(
        override_usage = "aho add [OPTIONS] <rule|decision|failed|next> <TEXT>\n       \
                          aho add [OPTIONS] note <FILE> <NAME> <TEXT>\n       \
                          aho add [OPTIONS] note <FILE:LINES> <TEXT>\n       \
                          aho add [OPTIONS] note <FILE> <TEXT>\n       \
                          aho add [OPTIONS] --replace <ID> <TEXT>\n       \
                          aho add [OPTIONS] -"
    )]
    Add {
        #[arg(
            help = "The kind and the text, which '-' reads from standard input. For a note, also what it is about: a file and the name of a symbol or section in it, or lines, as in a.rs:40-80; without these, it is about the whole file. Or only '-' for several from standard input"
        )]
        #[arg(required = true, value_name = "ARGS")]
        args: Vec<OsString>,

        #[arg(
            help = "Put this in the place of ID, which keeps its number; a note without a place is about the same one"
        )]
        #[arg(long, value_name = "ID")]
        replace: Option<String>,

        #[arg(
            help = "For a note: of several symbols with the name, take the innermost one that holds line N"
        )]
        #[arg(long, value_name = "N", value_parser = parse_limit)]
        line: Option<NonZeroUsize>,

        #[arg(
            help = "The run of ash that shows it, as in 12. If that has failed, nothing is noted, except by 'failed'; once the code changes, 'aho' says so. For decision, failed and note"
        )]
        #[arg(long, value_name = "N", value_parser = parse_run)]
        run: Option<u64>,
    },

    #[command(about = "Mark a 'next' as done")]
    Done {
        #[arg(help = "Numbers of entries, as in 4")]
        #[arg(required = true, value_name = "ID")]
        ids: Vec<String>,
    },

    #[command(about = "Delete entries and notes")]
    Rm {
        #[arg(help = "Numbers of entries, as in 4, and of notes, as in n12")]
        #[arg(required = true, value_name = "ID")]
        ids: Vec<String>,
    },

    #[command(about = "List notes, and whether their text is still the same")]
    Notes {
        #[arg(help = "Only notes about these files, or about files in these directories")]
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,

        #[arg(help = "Look for the files in this worktree of the repository")]
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,

        #[arg(help = "Pass over the first N notes")]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,
    },

    #[command(about = "Show an entry, or a note and what has changed in its text")]
    Show {
        #[arg(help = "The number of an entry, as in 4, or of a note, as in n12")]
        id: String,

        #[arg(help = "Look for the file of the note in this worktree of the repository")]
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,

        #[arg(help = "Pass over the first N lines of the changes")]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,

        #[arg(help = "Print only the line after the skipped ones, from column N on")]
        #[arg(long, value_name = "N", value_parser = parse_limit)]
        col: Option<NonZeroUsize>,

        #[arg(help = "Characters shown of a single line [env: ARD_MAX_LINE_LEN] [default: 300]")]
        #[arg(long, value_name = "N", value_parser = parse_limit)]
        max_line_len: Option<NonZeroUsize>,
    },

    #[command(about = "Print the skill of a command, which tells an agent how to use it")]
    #[command(alias = "help")]
    Skills {
        #[arg(help = "Name of a command [default: the skill of aho as a whole]")]
        command: Option<String>,
    },
}

impl Cli {
    pub fn limits(&self) -> Overrides {
        let max_line_len = match &self.command {
            Some(Command::Show { max_line_len, .. }) => *max_line_len,
            _ => None,
        };
        Overrides {
            max_chars: self.max_chars,
            max_line_len,
            ..Overrides::default()
        }
    }

    pub fn name(&self) -> &'static str {
        match self.command {
            None => "handover",
            Some(Command::Add { .. }) => "add",
            Some(Command::Done { .. }) => "done",
            Some(Command::Rm { .. }) => "rm",
            Some(Command::Notes { .. }) => "notes",
            Some(Command::Show { .. }) => "show",
            Some(Command::Skills { .. }) => "skills",
        }
    }
}
