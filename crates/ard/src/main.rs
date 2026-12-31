mod habits;
mod shim_calls;
mod skills;

use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Read, Write};
use std::mem::ManuallyDrop;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::exit;

use ard::config::{self, Config, OnInvalid, Overrides};
use ard::diff;
use ard::digest;
use ard::elsewhere;
use ard::feeder::{self, Source};
use ard::files::Filter;
use ard::history::{blame, log, version};
use ard::language::Language;
use ard::lookup::{self, Answers, Request, lines, of_tests};
use ard::model::{Envelope, Error, ErrorCode, ExitCode};
use ard::names::{self, Bound};
use ard::notes;
use ard::outlines;
use ard::places::{self, Place};
use ard::reader::{self, Selection, Span};
use ard::resume::command_line;
use ard::search::{self, Globs, Listing, Query};
use ard::shim::{self, install};
use ard::similar;
use ard::symbol::{self, NotFound};
use ard::table::select;
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};

const COMMANDS: [&str; 15] = [
    "read", "outline", "symbol", "search", "diff", "log", "blame", "note", "bind", "unbind",
    "shims", "exec", "env", "skills", "help",
];

const INTERNAL: &str = "__shim";

#[cfg(feature = "pdf")]
#[global_allocator]
static ALLOCATOR: ard::document::guard::Allocator = ard::document::guard::Allocator;

#[cfg(unix)]
#[used]
#[cfg_attr(not(target_vendor = "apple"), unsafe(link_section = ".init_array"))]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__mod_init_func")
)]
static AT_STARTUP: extern "C" fn() = shim::sys::note_startup_state;

const PLANNED: [&str; 2] = ["batch", "mcp"];

#[derive(Parser)]
#[command(about = "Read code within a fixed character budget")]
#[command(version, arg_required_else_help = true, disable_help_subcommand = true)]
struct Cli {
    #[arg(
        help = "Do this in another directory: 'ard -C DIR diff'. '-C' comes before the command, and every path is one from DIR"
    )]
    #[arg(short = 'C', value_name = "DIR")]
    directory: Option<PathBuf>,

    #[arg(
        help = "Print the result as one JSON object, with the next command as an argument array"
    )]
    #[arg(long, global = true)]
    json: bool,

    #[arg(help = "Character budget for the output body [env: ARD_MAX_CHARS] [default: 12000]")]
    #[arg(long, global = true, value_name = "N", value_parser = config::parse_limit)]
    max_chars: Option<NonZeroUsize>,

    #[arg(help = "Characters shown of a single line [env: ARD_MAX_LINE_LEN] [default: 300]")]
    #[arg(long, global = true, value_name = "N", value_parser = config::parse_limit)]
    max_line_len: Option<NonZeroUsize>,

    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Subcommand)]
enum Command {
    #[command(about = "Print lines of text files, numbered")]
    Read(ReadArgs),

    #[command(
        about = "List the symbols of source files, SQL, Terraform and the like, the columns of CSV files, the parts of Markdown, JSON, YAML, XML and settings, or the files of directories"
    )]
    Outline {
        #[arg(help = "Source files or directories [default: the current directory]")]
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,

        #[arg(
            help = "Leave out the first N symbols, or lines of a directory, to continue an outline"
        )]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,

        #[command(flatten)]
        filter: FilterArgs,

        #[command(flatten)]
        at: At,
    },

    #[command(about = "Print functions, types and other symbols by name")]
    #[command(override_usage = "ard symbol [OPTIONS] [PATH] <NAME>...\n       \
                          ard symbol [OPTIONS] <FILE:LINE>...")]
    Symbol {
        #[arg(
            help = "Names of symbols; before or after them, the file or directory to look in. Or only lines of files, as in a.rs:40, for the functions that hold them"
        )]
        #[arg(required = true, value_name = "NAME")]
        args: Vec<OsString>,

        #[arg(
            help = "Of several symbols with the name in a file, print the innermost one that holds line N"
        )]
        #[arg(long, value_name = "N", value_parser = config::parse_limit)]
        line: Option<NonZeroUsize>,

        #[arg(help = "Print the code only, without line numbers")]
        #[arg(short = 'N', long = "no-line-number")]
        no_line_numbers: bool,

        #[arg(
            help = "Pass over the first N of the symbols that have the name in a directory, or of the rows of a CSV file"
        )]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,

        #[command(flatten)]
        filter: FilterArgs,

        #[command(flatten)]
        at: At,
    },

    #[command(about = "Find lines that match a regular expression")]
    #[command(
        args_override_self = true,
        override_usage = "ard search [OPTIONS] <PATTERN> [PATH]...\n       \
                          ard search [OPTIONS] -e <PATTERN>... [PATH]..."
    )]
    Search(SearchArgs),

    #[command(about = "Show what changed in a git or jj repository")]
    Diff(DiffArgs),

    #[command(about = "List the commits of a repository, a file or a function")]
    Log(LogArgs),

    #[command(about = "Show which commit last changed each line of a file")]
    Blame(BlameArgs),

    #[command(
        about = "Remember conclusions, and check whether the code that they are about has changed"
    )]
    #[command(arg_required_else_help = true, disable_help_subcommand = true)]
    Note {
        #[command(subcommand)]
        action: NoteAction,
    },

    #[command(about = "Give a directory a short name, or list the names")]
    Bind {
        #[arg(help = "The name, of lowercase letters, digits, '-' and '_'")]
        #[arg(requires = "dir")]
        name: Option<String>,

        #[arg(help = "The directory that '@NAME' stands for from now on")]
        dir: Option<PathBuf>,

        #[arg(help = "Take the name away from another directory")]
        #[arg(long)]
        force: bool,
    },

    #[command(about = "Take the name of a directory away")]
    Unbind {
        #[arg(help = "The name")]
        name: String,
    },

    #[command(about = "Create stand-ins for sed, cat, head, tail and grep")]
    Shims {
        #[arg(help = "Directory for the stand-ins, such as ~/.ard/shims")]
        dir: PathBuf,

        #[arg(help = "Only check that they are complete and from this version")]
        #[arg(long)]
        check: bool,
    },

    #[command(about = "Run a command with the stand-ins active")]
    Exec {
        #[arg(help = "Directory made by 'ard shims' [env: ARD_SHIM_DIR] [default: ~/.ard/shims]")]
        #[arg(long, value_name = "DIR")]
        shims: Option<PathBuf>,

        #[arg(help = "Command and its arguments")]
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },

    #[command(about = "Print shell commands that activate the stand-ins for bash -c")]
    Env {
        #[arg(help = "Directory made by 'ard shims'")]
        dir: PathBuf,
    },

    #[command(about = "Print the skill of a command, which tells an agent how to use it")]
    #[command(alias = "help")]
    Skills {
        #[arg(help = "Name of a command [default: the skill of ard as a whole]")]
        command: Option<String>,
    },

    #[command(external_subcommand)]
    Planned(Vec<OsString>),
}

#[derive(clap::Subcommand)]
enum NoteAction {
    #[command(about = "Write down a conclusion about a symbol, a section or lines")]
    #[command(
        override_usage = "ard note add [OPTIONS] <FILE> <NAME> <TEXT>\n       \
                          ard note add [OPTIONS] <FILE:LINES> <TEXT>\n       \
                          ard note add [OPTIONS] --replace <ID> <TEXT>\n       \
                          ard note add [OPTIONS] -"
    )]
    Add {
        #[arg(
            help = "A file and the name of a symbol or section in it, or lines, as in a.rs:40-80; then the conclusion, of up to 300 characters. Or '-' for several notes from standard input, a JSON object in each line"
        )]
        #[arg(required = true, value_name = "ARGS")]
        args: Vec<OsString>,

        #[arg(
            help = "Put this in the place of note ID, which keeps its number; without a place, it is about the same one"
        )]
        #[arg(long, value_name = "ID")]
        replace: Option<String>,

        #[arg(help = "Of several symbols with the name, take the innermost one that holds line N")]
        #[arg(long, value_name = "N", value_parser = config::parse_limit)]
        line: Option<NonZeroUsize>,

        #[arg(help = "Session that the note belongs to [default: the one of 'ash']")]
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },

    #[command(about = "List notes, and whether their text is still the same")]
    List {
        #[arg(help = "Only notes about these files, or about files in these directories")]
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,

        #[arg(help = "List the notes of this session; can be given more than once")]
        #[arg(long = "session", value_name = "ID")]
        sessions: Vec<String>,

        #[arg(help = "Look for the files in this worktree of the repository")]
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,

        #[arg(help = "Pass over the first N notes")]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,
    },

    #[command(about = "Show a note, and what has changed in its text")]
    Show {
        #[arg(help = "The number of a note, as in n12")]
        id: String,

        #[arg(help = "Look for the file in this worktree of the repository")]
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,

        #[arg(help = "Pass over the first N lines of the changes")]
        #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
        skip: usize,

        #[arg(help = "Print only the line after the skipped ones, from column N on")]
        #[arg(long, value_name = "N", value_parser = config::parse_limit)]
        col: Option<NonZeroUsize>,
    },

    #[command(about = "Delete notes")]
    Rm {
        #[arg(help = "Numbers of notes, as in n12")]
        #[arg(required = true, value_name = "ID")]
        ids: Vec<String>,

        #[arg(help = "Session that the notes belong to [default: the one of 'ash']")]
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
}

fn refuse_several_directories(args: &[OsString], operands: &[OsString]) -> Result<(), Error> {
    let given = || args.iter().chain(operands);
    if given().count() < 2 || !given().all(|arg| Path::new(arg).is_dir()) {
        return Ok(());
    }
    let command = |dir: &OsString| {
        let shown = names::named_arg(dir);
        let words = match names::alone(&shown) {
            _ if dir == "." => vec!["ard".into(), "diff".into()],
            Some(_) => vec!["ard".into(), shown.into_owned(), "diff".into()],
            None => vec!["ard".into(), "-C".into(), shown.into_owned(), "diff".into()],
        };
        command_line(&words).unwrap_or_default()
    };
    let commands: Vec<String> = given().map(command).collect();
    Err(Error::new(
        ErrorCode::Usage,
        format!(
            "'ard diff' takes one directory\nuse: {}",
            commands.join(" && ")
        ),
    ))
}

impl Cli {
    fn take_tests_as_symbols(&mut self) -> Result<(), Error> {
        if !matches!(self.command, Command::Symbol { .. }) {
            return Ok(());
        }
        let config = self.config()?;
        let Command::Symbol { args, at, .. } = &mut self.command else {
            return Ok(());
        };
        if let Some(names) = of_tests::as_names(args) {
            *args = names;
        } else if at.revision.is_none()
            && let Some(lines) = of_tests::as_lines(args, &config)
        {
            *args = lines?;
        }
        Ok(())
    }
}

impl Command {
    fn expand_names(&mut self) -> Result<(), Error> {
        let paths = |paths: &mut Vec<PathBuf>| {
            for path in paths {
                *path = names::expand_path(path.as_os_str())?.into();
            }
            Ok(())
        };
        let expand = |arg: &mut OsString| names::expand(arg).map(|whole| *arg = whole);
        let expand_dir = |dir: &mut PathBuf| {
            names::expand_path(dir.as_os_str()).map(|whole| *dir = whole.into())
        };
        match self {
            Self::Read(ReadArgs { files, .. }) => {
                for file in files {
                    *file = names::expand_path(file)?;
                }
                Ok(())
            }
            Self::Outline { paths: given, .. } => paths(given),
            Self::Symbol { args, .. } if args.first().is_some_and(|arg| lines::is_place(arg)) => {
                for arg in args {
                    *arg = names::expand_path(arg)?;
                }
                Ok(())
            }
            Self::Symbol { args, .. } => match &mut args[..] {
                [first, .., last] => expand(first).and_then(|()| expand(last)),
                _ => Ok(()),
            },
            Self::Search(args) => {
                if !args.patterns.is_empty()
                    && let Some(first) = &mut args.pattern
                {
                    *first = names::expand_path(first)?;
                }
                paths(&mut args.paths)
            }
            Self::Diff(DiffArgs { args, operands, .. }) => {
                args.iter_mut().chain(&mut *operands).try_for_each(expand)?;
                refuse_several_directories(args, operands)
            }
            Self::Log(LogArgs { args, operands, .. }) => {
                args.iter_mut().chain(operands).try_for_each(expand)
            }
            Self::Blame(BlameArgs { file, .. }) => {
                *file = names::expand_path(file)?;
                Ok(())
            }
            Self::Note { action } => match action {
                NoteAction::List {
                    paths: given, root, ..
                } => {
                    paths(given)?;
                    root.iter_mut().try_for_each(expand_dir)
                }
                NoteAction::Show { root, .. } => root.iter_mut().try_for_each(expand_dir),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }
}

#[derive(clap::Args)]
struct ReadArgs {
    #[arg(
        help = "Files, each with the lines to read if not all, as in a.rs:10-40,80-95; or '-' for output that is piped in"
    )]
    #[arg(required = true, value_name = "FILE[:LINES]")]
    files: Vec<OsString>,

    #[arg(help = "First line [default: 1]")]
    #[arg(short, long, value_name = "START", value_parser = config::parse_limit)]
    start: Option<NonZeroUsize>,

    #[arg(help = "Last line, included")]
    #[arg(short, long, value_name = "END", value_parser = config::parse_limit)]
    end: Option<NonZeroUsize>,

    #[arg(help = "Number of lines, instead of -e")]
    #[arg(short = 'n', long, value_name = "LIMIT", value_parser = config::parse_limit)]
    #[arg(conflicts_with = "end")]
    limit: Option<NonZeroUsize>,

    #[arg(help = "Only the last N lines of a file")]
    #[arg(long, value_name = "N", value_parser = config::parse_limit)]
    #[arg(conflicts_with_all = ["start", "end", "limit", "col"])]
    tail: Option<NonZeroUsize>,

    #[arg(help = "Print only line START, from column N on, without the line limit")]
    #[arg(long, value_name = "N", value_parser = config::parse_limit)]
    #[arg(requires = "start", conflicts_with_all = ["end", "limit"])]
    col: Option<NonZeroUsize>,

    #[arg(help = "Print the code only, without line numbers")]
    #[arg(short = 'N', long = "no-line-number")]
    no_line_numbers: bool,

    #[arg(help = "Take the file as a log: print its start, its end and the errors in it")]
    #[arg(long, conflicts_with_all = ["start", "end", "limit", "tail", "col", "raw"])]
    log: bool,

    #[arg(help = "Show the JSON of a notebook as it is in the file")]
    #[arg(long)]
    raw: bool,

    #[command(flatten)]
    at: At,
}

#[derive(clap::Args, Clone)]
struct At {
    #[arg(help = "Read the file as it was in this revision of git or jj")]
    #[arg(short = 'r', long = "revision", value_name = "REVISION")]
    revision: Option<String>,
}

impl At {
    fn file(&self, file: &Path) -> Result<PathBuf, Error> {
        match &self.revision {
            Some(revision) => version::at(revision, file),
            None => Ok(places::undo_git_bash(file.as_os_str()).into()),
        }
    }

    fn files(&self, files: &[PathBuf]) -> Result<Vec<PathBuf>, Error> {
        if self.revision.is_some() && files.is_empty() {
            return Err(Error::new(ErrorCode::Usage, "-r needs the name of a file"));
        }
        files.iter().map(|file| self.file(file)).collect()
    }
}

#[derive(clap::Args)]
struct LogArgs {
    #[arg(
        help = "A revision or range of git, then a file, then a name in it; each may be left out"
    )]
    #[arg(value_name = "REVISION|FILE|NAME")]
    args: Vec<OsString>,

    #[arg(help = "A file, and a name in it")]
    #[arg(last = true, value_name = "FILE")]
    operands: Vec<OsString>,

    #[arg(help = "In jj, the revisions to list [default: ::@]")]
    #[arg(short, long, value_name = "REVSET")]
    revisions: Option<String>,

    #[arg(
        help = "In jj, do not look at the files of the working copy, and take it as last recorded"
    )]
    #[arg(long)]
    ignore_working_copy: bool,

    #[arg(help = "Of several symbols with the name, take the innermost one that holds line N")]
    #[arg(long, value_name = "N", value_parser = config::parse_limit)]
    line: Option<NonZeroUsize>,

    #[arg(help = "Print whole messages, and authors")]
    #[arg(long)]
    full: bool,

    #[arg(help = "Commits to list [default: 20]")]
    #[arg(short = 'n', value_name = "LIMIT", value_parser = config::parse_limit)]
    limit: Option<NonZeroUsize>,

    #[arg(help = "Pass over the first N commits")]
    #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
    skip: usize,
}

#[derive(clap::Args, Clone)]
struct BlameArgs {
    #[arg(help = "A file, with the lines to look at if not all, as in a.rs:10-40,80-95")]
    #[arg(value_name = "FILE[:LINES]")]
    file: OsString,

    #[arg(help = "Name of a function or type, instead of lines")]
    name: Option<String>,

    #[arg(help = "Of several symbols with the name, take the innermost one that holds line N")]
    #[arg(long, value_name = "N", value_parser = config::parse_limit)]
    line: Option<NonZeroUsize>,

    #[command(flatten)]
    at: At,
}

#[derive(clap::Args)]
#[command(about = "Which files of a directory to take")]
struct FilterArgs {
    #[arg(help = "In directories, take files that .gitignore and .ignore exclude, too")]
    #[arg(long)]
    no_ignore: bool,

    #[arg(help = "In directories, take hidden files, too; .git only together with --no-ignore")]
    #[arg(long)]
    hidden: bool,
}

impl FilterArgs {
    fn filter(&self) -> Filter {
        Filter {
            no_ignore: self.no_ignore,
            hidden: self.hidden,
        }
    }
}

#[derive(clap::Args)]
struct SearchArgs {
    #[arg(help = "Regular expression to look for")]
    #[arg(required_unless_present = "patterns")]
    pattern: Option<OsString>,

    #[arg(help = "Look for this pattern, too; with -e, all other arguments are paths")]
    #[arg(
        short = 'e',
        long = "regexp",
        value_name = "PATTERN",
        allow_hyphen_values = true
    )]
    patterns: Vec<String>,

    #[arg(
        help = "Files or directories to search, or '-' for standard input [default: what a pipe brings, or else the current directory]"
    )]
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,

    #[arg(help = "List the files with a match, and no lines")]
    #[arg(short = 'l', long = "files-with-matches")]
    names: bool,

    #[arg(help = "Print the number of matching lines of each file, and no lines")]
    #[arg(short, long)]
    count: bool,

    #[arg(help = "List the files without a match")]
    #[arg(short = 'L', long = "files-without-match")]
    lacking: bool,

    #[arg(help = "Print nothing; the exit code is 0 if there is a match, else 1")]
    #[arg(short, long)]
    quiet: bool,

    #[arg(help = "Search only files that GLOB matches, or with '!GLOB' only others")]
    #[arg(short = 'g', long = "glob", value_name = "GLOB")]
    globs: Vec<String>,

    #[arg(help = "Search only files of this type, such as rust, py or ts, as in ripgrep")]
    #[arg(short = 't', long = "type", value_name = "TYPE")]
    types: Vec<String>,

    #[arg(help = "Leave out files of this type")]
    #[arg(short = 'T', long = "type-not", value_name = "TYPE")]
    types_not: Vec<String>,

    #[arg(help = "Print the whole function or type that each match is in")]
    #[arg(short = 'W', long = "function-context")]
    whole: bool,

    #[arg(help = "Lines of context on each side of a match [default: 0, or 3 with -W]")]
    #[arg(short = 'C', long, value_name = "N")]
    context: Option<usize>,

    #[arg(help = "Lines of context after a match, whatever -C says")]
    #[arg(short = 'A', long = "after-context", value_name = "N")]
    after: Option<usize>,

    #[arg(help = "Lines of context before a match, whatever -C says")]
    #[arg(short = 'B', long = "before-context", value_name = "N")]
    before: Option<usize>,

    #[arg(help = "Print only what matches of each line, every match on a line of its own")]
    #[arg(short, long)]
    only_matching: bool,

    #[arg(help = "Find the lines that do not match")]
    #[arg(short = 'v', long = "invert-match")]
    invert: bool,

    #[arg(help = "Ignore case")]
    #[arg(short, long)]
    ignore_case: bool,

    #[arg(help = "Ignore case unless PATTERN has an uppercase letter")]
    #[arg(short = 'S', long)]
    smart_case: bool,

    #[arg(help = "Take PATTERN as plain text")]
    #[arg(short = 'F', long = "fixed-strings")]
    fixed: bool,

    #[arg(help = "Match only whole words")]
    #[arg(short = 'w', long = "word-regexp")]
    words: bool,

    #[arg(help = "Match only whole lines")]
    #[arg(short = 'x', long = "line-regexp")]
    whole_line: bool,

    #[arg(help = "Print no line numbers")]
    #[arg(short = 'N', long = "no-line-number")]
    no_line_numbers: bool,

    #[arg(
        help = "Matching lines to print, over all files [env: ARD_MAX_MATCHES] [default: all if they fit, else 20]; with -l and -c, files [default: all]"
    )]
    #[arg(short, long = "max-count", value_name = "MAX", value_parser = config::parse_limit)]
    max_matches: Option<NonZeroUsize>,

    #[arg(help = "Pass over the first N matching lines; files with -l and -c")]
    #[arg(long, value_name = "N", default_value_t = 0)]
    skip: usize,

    #[arg(help = "Search files that .gitignore and .ignore exclude, too")]
    #[arg(long)]
    no_ignore: bool,

    #[arg(help = "Search hidden files, too; .git only together with --no-ignore")]
    #[arg(long)]
    hidden: bool,

    #[arg(help = "Follow symbolic links in directories")]
    #[arg(long)]
    follow: bool,

    #[arg(help = "As in grep: search the current directory if no path is given")]
    #[arg(short, long, hide = true)]
    recursive: bool,

    #[arg(help = "Go down at most N levels of directories; 1 is for the files right in PATH")]
    #[arg(long, value_name = "N")]
    max_depth: Option<usize>,
}

#[derive(clap::Args)]
struct DiffArgs {
    #[arg(help = "Revisions of git, then a file, then a name in it; each may be left out")]
    #[arg(value_name = "REVISION|FILE|NAME")]
    args: Vec<OsString>,

    #[arg(help = "A file, and a name in it")]
    #[arg(last = true, value_name = "FILE")]
    operands: Vec<OsString>,

    #[arg(help = "In git, only what is staged")]
    #[arg(long, visible_alias = "cached", conflicts_with_all = ["revisions", "from", "to"])]
    staged: bool,

    #[arg(help = "In jj, the changes in these revisions [default: @]")]
    #[arg(short, long, value_name = "REVSET", conflicts_with_all = ["from", "to"])]
    revisions: Option<String>,

    #[arg(help = "In jj, compare from this revision [default: @]")]
    #[arg(long, value_name = "REVSET")]
    from: Option<String>,

    #[arg(help = "In jj, compare to this revision [default: @]")]
    #[arg(long, value_name = "REVSET")]
    to: Option<String>,

    #[arg(
        help = "In jj, do not look at the files of the working copy, and take it as last recorded"
    )]
    #[arg(long, conflicts_with = "staged")]
    ignore_working_copy: bool,

    #[arg(help = "Print an overview, even if the whole change is short or in one file")]
    #[arg(long)]
    stat: bool,

    #[arg(help = "Show the lines, too, in which nothing but a name was replaced")]
    #[arg(long)]
    full: bool,

    #[arg(help = "Pass over the first N files, symbols or lines, to continue an output")]
    #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
    skip: usize,

    #[arg(help = "Print only the line after the skipped ones, from column N on")]
    #[arg(long, value_name = "N", value_parser = config::parse_limit)]
    #[arg(conflicts_with = "stat")]
    col: Option<NonZeroUsize>,
}

impl DiffArgs {
    fn query(&self, is_json: bool) -> diff::Query {
        diff::Query {
            request: diff::Request {
                args: self.args.clone(),
                operands: self.operands.clone(),
                is_staged: self.staged,
                revisions: self.revisions.clone(),
                from: self.from.clone(),
                to: self.to.clone(),
                ignore_working_copy: self.ignore_working_copy,
            },
            stat: self.stat,
            skip: self.skip,
            col: self.col.map(NonZeroUsize::get),
            full: self.full,
            is_json,
        }
    }
}

impl SearchArgs {
    fn listing(&self) -> Option<Listing> {
        if self.lacking {
            Some(Listing::Lacking)
        } else if self.count {
            Some(Listing::Counts)
        } else {
            self.names.then_some(Listing::Names)
        }
    }

    fn query(&self) -> Result<Query, Error> {
        let usage = |message: &str| Error::new(ErrorCode::Usage, message);
        let mut paths = self.paths.clone();
        let mut patterns = self.patterns.clone();
        if let Some(first) = &self.pattern {
            if patterns.is_empty() {
                let pattern = first.to_str().map(str::to_owned);
                patterns.push(pattern.ok_or_else(|| usage("the pattern is not valid Unicode"))?);
            } else {
                paths.insert(0, first.into());
            }
        }
        let mut unread = None;
        let mut is_unclear = false;
        if paths.is_empty() {
            match feeder::choose(self.asks_for_directory()) {
                Source::Stdin => paths.push(search::STDIN.into()),
                Source::Directory(what) => unread = what,
                Source::Unclear => is_unclear = true,
            }
        }
        for path in &mut paths {
            if cfg!(unix) && (path == "/dev/stdin" || path == "/dev/fd/0") {
                *path = search::STDIN.into();
            }
        }
        if paths.iter().any(|path| search::is_stdin(path)) && feeder::is_typed() {
            return Err(usage(
                "standard input is a terminal; use './-' for a file called '-'",
            ));
        }
        if self.only_matching && self.invert && self.listing().is_none() {
            return Err(usage(
                "-o shows what matches, and with -v there is nothing that does; leave out one",
            ));
        }
        let ignores_case = || {
            self.smart_case
                && !patterns
                    .iter()
                    .any(|one| search::has_uppercase(one, self.fixed))
        };
        let ignore_case = self.ignore_case || ignores_case();
        let context = self
            .context
            .unwrap_or_else(|| Query::default_context(self.whole));
        let (pattern, fixed) = match &patterns[..] {
            [one] => (one.clone(), self.fixed),
            _ => (search::any_of(&patterns, self.fixed), false),
        };
        let query = Query {
            pattern,
            paths,
            globs: Globs::new(self.globs.clone())?.with_types(&self.types, &self.types_not)?,
            listing: self.listing(),
            before: self.before.unwrap_or(context),
            after: self.after.unwrap_or(context),
            whole: self.whole,
            only_matching: self.only_matching,
            ignore_case,
            fixed,
            words: self.words,
            whole_line: self.whole_line,
            invert: self.invert,
            skip: self.skip,
            no_ignore: self.no_ignore,
            hidden: self.hidden,
            follow: self.follow,
            max_depth: self.max_depth,
            unread,
            piped: None,
        };
        match is_unclear {
            true => Err(query.unclear_source()),
            false => Ok(query),
        }
    }

    fn asks_for_directory(&self) -> bool {
        let names = [&self.globs, &self.types, &self.types_not];
        names.iter().any(|names| !names.is_empty())
            || self.max_depth.is_some()
            || [self.recursive, self.no_ignore, self.hidden, self.follow].contains(&true)
    }
}

impl ReadArgs {
    fn selection(&self) -> Selection {
        if let Some(count) = self.tail {
            return Selection::Last { count: count.get() };
        }
        let start = self.start.map_or(1, NonZeroUsize::get);
        if let Some(col) = self.col {
            let col = col.get();
            return Selection::Column { line: start, col };
        }
        let last_of = |limit: NonZeroUsize| start.saturating_add(limit.get() - 1);
        let end = self.end.map(NonZeroUsize::get);
        let end = end.or(self.limit.map(last_of));
        Selection::Lines { start, end }
    }

    fn has_no_selection(&self) -> bool {
        let given = [self.start, self.end, self.limit, self.tail];
        given.iter().all(Option::is_none)
    }

    fn places(&self) -> Result<Vec<Place>, Error> {
        let mut places: Vec<Place> = self
            .files
            .iter()
            .map(|arg| Place::parse(&places::undo_git_bash(arg)))
            .collect();
        if self.at.revision.is_some() {
            for place in &mut places {
                place.path = self.at.file(&place.path)?;
            }
        }
        if self.has_no_selection() {
            return Ok(places);
        }
        match self.selection() {
            Selection::Lines { start, end } => places::apply(&mut places, Span { start, end })?,
            _ if places.len() == 1 && places[0].spans.is_empty() => {}
            _ => {
                return Err(Error::new(
                    ErrorCode::Usage,
                    if self.tail.is_some() {
                        "--tail reads the end of one file, given without lines"
                    } else {
                        "--col reads one line of one file, given with -s"
                    },
                ));
            }
        }
        Ok(places)
    }
}

struct Output {
    stdout: Vec<u8>,
    stderr: String,
    code: ExitCode,
}

impl From<Vec<u8>> for Output {
    fn from(stdout: Vec<u8>) -> Self {
        Self {
            stdout,
            stderr: String::new(),
            code: ExitCode::Success,
        }
    }
}

impl Output {
    fn of_several(cli: &Cli, errors: Vec<String>, print: impl FnOnce() -> String) -> Self {
        let code = if errors.is_empty() {
            ExitCode::Success
        } else {
            ExitCode::Error
        };
        let end = if cli.json { "\n" } else { "" };
        let errors = errors.iter().map(|error| format!("error: {error}\n"));
        Self {
            stdout: (print() + end).into(),
            stderr: if cli.json {
                String::new()
            } else {
                errors.collect()
            },
            code,
        }
    }
}

struct Failure {
    command: Option<&'static str>,
    error: Error,
    report: Option<String>,
}

impl Failure {
    fn new(command: Option<&'static str>, error: Error) -> Self {
        Self {
            command,
            error,
            report: None,
        }
    }
}

fn main() -> std::process::ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().collect();
    if let Some(name) = args.first().and_then(|arg0| shim::invoked_as(arg0)) {
        exit(shim_calls::run_shim(name, &args));
    }
    if args.get(1).is_some_and(|arg| arg == INTERNAL) {
        exit(shim_calls::run_internal(&args[2..]));
    }
    if let Err(error) = go_elsewhere(&mut args) {
        return report_failure(Failure::new(None, error), wants_json(&args)).into();
    }
    let command = name_command(&mut args);
    let json = wants_json(&args);
    if let CommandName::Known(Some(name)) = command
        && let Some(index) = args.iter().skip(1).position(|arg| arg == name)
    {
        let given = args.split_off(index + 2);
        match habits::translate(&Cli::command(), name, &given) {
            Ok(own) => args.extend(own),
            Err(error) => return report_failure(Failure::new(Some(name), error), json).into(),
        }
    }
    let result = match command {
        CommandName::Mistyped(error) => Err(Failure::new(Some("read"), error)),
        CommandName::Known(name) => match Cli::try_parse_from(&args) {
            Ok(mut cli) => match cli
                .take_tests_as_symbols()
                .and_then(|()| cli.command.expand_names())
            {
                Ok(()) => run(&cli, name),
                Err(error) => Err(Failure::new(name, error)),
            },
            Err(error) => return report_parse_error(&error, name, &args, json).into(),
        },
    };
    let code = match result {
        Ok(output) => match emit(io::stdout(), output.stdout, output.code) {
            code if output.stderr.is_empty() => code,
            code => emit(io::stderr(), output.stderr, code),
        },
        Err(failure) => report_failure(failure, json),
    };
    digest::stdin::honour_signal();
    code.into()
}

fn run(cli: &Cli, name: Option<&'static str>) -> Result<Output, Failure> {
    #[cfg(feature = "pdf")]
    if matches!(cli.command, Command::Read(_)) {
        ard::document::guard::silence_panics();
    }
    if let Command::Symbol {
        args,
        line,
        skip,
        filter,
        at,
        ..
    } = &cli.command
    {
        let whole: Vec<OsString> = args.iter().map(|arg| places::undo_git_bash(arg)).collect();
        if whole.first().is_some_and(|arg| lines::is_place(arg)) {
            return print_symbols_at(cli, &whole, at, *line);
        }
        let request = symbol_request(args, at).map_err(|error| Failure::new(name, error))?;
        let request = Request {
            line: line.map(NonZeroUsize::get),
            skip: *skip,
            filter: filter.filter(),
            ..request
        };
        let config = cli.config().map_err(|error| Failure::new(name, error))?;
        let request = request.with_directory_last(&config);
        if let Some(file) = request.file()
            && Language::of(file).is_some_and(Language::is_table)
        {
            return print_rows(cli, file, &request, &config).map(Output::from);
        }
        return match (request.file(), &request.names[..]) {
            (Some(file), [symbol]) => print_symbol(cli, file, symbol, *line).map(Output::from),
            _ => print_symbols(cli, &request),
        };
    }
    if let Command::Search(args) = &cli.command
        && args.quiet
    {
        return find_quietly(cli, args).map_err(|error| Failure::new(name, error));
    }
    if let Command::Note { action } = &cli.command {
        return answer_note(cli, action);
    }
    if let Command::Log(args) = &cli.command {
        return print_history(cli, args).map(Output::from);
    }
    if let Command::Blame(args) = &cli.command {
        return print_blame(cli, args).map(Output::from);
    }
    if let Command::Diff(args) = &cli.command {
        return print_diff(cli, args).map(Output::from);
    }
    let output = match &cli.command {
        Command::Read(args) => print_places(cli, args),
        Command::Search(args) => print_matches(cli, args),
        Command::Outline {
            paths,
            skip,
            filter,
            at,
        } => at.files(paths).and_then(|paths| {
            let request = outlines::Request {
                paths,
                skip: *skip,
                filter: filter.filter(),
            };
            print_outlines(cli, &request)
        }),
        _ => answer(cli).map(Output::from),
    };
    output.map_err(|error| Failure::new(name, error))
}

fn symbol_request(args: &[OsString], at: &At) -> Result<Request, Error> {
    let mut args = args.to_vec();
    if let [first, _, ..] = &mut args[..] {
        *first = places::undo_git_bash(first);
    }
    let mut request = Request::parse(&args)?;
    if at.revision.is_some() {
        let files: Vec<PathBuf> = request.path.into_iter().collect();
        request.path = at.files(&files)?.pop();
    }
    Ok(request)
}

fn print_places(cli: &Cli, args: &ReadArgs) -> Result<Output, Error> {
    let (config, limits) = (cli.config()?, cli.limits());
    if args.log || args.files.iter().any(|file| file == "-") {
        return print_log(cli, args, &config, &limits);
    }
    let places = args.places()?;
    if let [place] = &places[..]
        && place.spans.len() <= 1
    {
        let selection = match place.spans[..] {
            [Span { start, end }] => Selection::Lines { start, end },
            _ => args.selection(),
        };
        let reading = reader::read(&place.path, selection, &config)?;
        return Ok(Output::from(if cli.json {
            json_line(&reading.to_envelope(&place.path, &limits))
        } else {
            reading.to_text(&place.path, &limits).into()
        }));
    }
    let readings = places::read(&places, &config);
    let errors = readings.errors().map(ToString::to_string).collect();
    Ok(Output::of_several(cli, errors, || {
        if cli.json {
            readings.to_json(&limits)
        } else {
            readings.to_text(&limits)
        }
    }))
}

fn print_matches(cli: &Cli, args: &SearchArgs) -> Result<Output, Error> {
    let limits = Overrides {
        max_matches: args.max_matches,
        ..cli.limits()
    };
    let env = |name: &str| std::env::var_os(name);
    let config = Config::resolve(&limits, OnInvalid::Reject, env)?;
    let query = args.query()?;
    if query.listing.is_some() {
        let result = search::list(&query, args.max_matches, &config)?;
        let errors = result
            .unreadable()
            .iter()
            .map(ToString::to_string)
            .collect();
        return Ok(Output::of_several(cli, errors, || match cli.json {
            true => result.to_envelope(&limits).to_json(),
            false => result.to_text(&limits),
        }));
    }
    let result = search::search(&query, &config)?;
    let errors = result
        .unreadable()
        .iter()
        .map(ToString::to_string)
        .collect();
    Ok(Output::of_several(cli, errors, || match cli.json {
        true => result.to_envelope(&limits).to_json(),
        false => result.to_text(&limits),
    }))
}

fn find_quietly(cli: &Cli, args: &SearchArgs) -> Result<Output, Error> {
    let query = args.query()?;
    let is_found = search::is_found(&query, &cli.config()?)?;
    let code = if is_found {
        ExitCode::Success
    } else {
        ErrorCode::NotFound.exit_code()
    };
    let hint = query.unread_hint().filter(|_| !cli.json);
    Ok(Output {
        code,
        stderr: hint.map_or(String::new(), |hint| hint + "\n"),
        ..Output::from(Vec::new())
    })
}

fn print_outlines(cli: &Cli, request: &outlines::Request) -> Result<Output, Error> {
    let limits = cli.limits();
    let outlines = ManuallyDrop::new(outlines::outlines(request, &cli.config()?));
    if outlines.is_single()
        && let Some(error) = outlines.errors().next()
    {
        return Err(error.clone());
    }
    let errors = outlines.errors().map(ToString::to_string).collect();
    Ok(Output::of_several(cli, errors, || {
        if cli.json {
            outlines.to_json(&limits)
        } else {
            outlines.to_text(&limits)
        }
    }))
}

fn print_log(
    cli: &Cli,
    args: &ReadArgs,
    config: &Config,
    limits: &Overrides,
) -> Result<Output, Error> {
    let usage = |message: &str| Err(Error::new(ErrorCode::Usage, message));
    let [file] = &args.files[..] else {
        return usage("a log is read by itself: give one file, or '-' for standard input");
    };
    let path = (file != "-").then(|| args.at.file(Path::new(file)));
    let path = path.transpose()?;
    let path = path.as_deref();
    let digest = match path {
        Some(path) => digest::read_file(path, config)?,
        None if args.at.revision.is_some() => return usage("-r needs the name of a file"),
        None if !args.has_no_selection() => {
            return usage(
                "standard input is read once and as a whole; save the output to a file to read \
                 parts of it",
            );
        }
        None if io::stdin().is_terminal() => {
            return usage("standard input is a terminal; use './-' for a file called '-'");
        }
        None => digest::read_stream(digest::stdin::Input::open(), config)?,
    };
    Ok(Output::from(if cli.json {
        json_line(&digest.to_envelope(path, limits))
    } else {
        digest.to_text(path, limits).into()
    }))
}

impl Cli {
    fn limits(&self) -> Overrides {
        Overrides {
            max_chars: self.max_chars,
            max_line_len: self.max_line_len,
            max_matches: None,
            no_line_numbers: match &self.command {
                Command::Read(args) => args.no_line_numbers,
                Command::Symbol {
                    no_line_numbers, ..
                } => *no_line_numbers,
                Command::Search(args) => args.no_line_numbers,
                _ => false,
            },
            raw: matches!(&self.command, Command::Read(args) if args.raw),
        }
    }

    fn config(&self) -> Result<Config, Error> {
        let env = |name: &str| std::env::var_os(name);
        Config::resolve(&self.limits(), OnInvalid::Reject, env)
    }
}

fn print_symbol(
    cli: &Cli,
    file: &Path,
    name: &str,
    line: Option<NonZeroUsize>,
) -> Result<Vec<u8>, Failure> {
    let limits = cli.limits();
    let line = line.map(NonZeroUsize::get);
    let result = cli.config().map_err(NotFound::from);
    let result = result.and_then(|config| symbol::symbol(file, name, line, &config));
    match result {
        Ok(extract) if cli.json => Ok(json_line(&extract.to_envelope(file, &limits))),
        Ok(extract) => Ok(extract.to_text(file, &limits).into()),
        Err(not_found) => Err(with_choices(cli, "symbol", not_found, name)),
    }
}

fn print_rows(
    cli: &Cli,
    file: &Path,
    request: &Request,
    config: &Config,
) -> Result<Vec<u8>, Failure> {
    let limits = cli.limits();
    let wanted = select::Request {
        path: file,
        names: &request.names,
        line: request.line,
        skip: request.skip,
    };
    match select::select(&wanted, config) {
        Ok(select::Answer::Row(extract)) if cli.json => {
            Ok(json_line(&extract.to_envelope(file, &limits)))
        }
        Ok(select::Answer::Row(extract)) => Ok(extract.to_text(file, &limits).into()),
        Ok(select::Answer::Rows(rows)) if cli.json => Ok(json_line(&rows.to_envelope(&limits))),
        Ok(select::Answer::Rows(rows)) => Ok(rows.to_text(&limits).into()),
        Err(select::NotFound { error, missing }) => {
            let report = missing.map(|missing| match cli.json {
                true => Envelope::failure_with("symbol", error.clone(), missing).to_json() + "\n",
                false => format!("error: {error}\n{}", missing.to_text()),
            });
            Err(Failure {
                report,
                ..Failure::new(Some("symbol"), error)
            })
        }
    }
}

fn with_choices(cli: &Cli, command: &'static str, not_found: NotFound, name: &str) -> Failure {
    let NotFound { error, choices } = not_found;
    let report = choices.map(|choices| {
        if cli.json {
            choices.to_envelope(command, error.clone()).to_json() + "\n"
        } else {
            names::in_message(&format!("error: {error}\n{}", choices.to_text(name)))
        }
    });
    Failure {
        report,
        ..Failure::new(Some(command), error)
    }
}

fn print_history(cli: &Cli, args: &LogArgs) -> Result<Vec<u8>, Failure> {
    let limits = cli.limits();
    let query = log::Query {
        args: args.args.clone(),
        operands: args.operands.clone(),
        revisions: args.revisions.clone(),
        line: args.line.map(NonZeroUsize::get),
        full: args.full,
        ignore_working_copy: args.ignore_working_copy,
        limit: args.limit.map(NonZeroUsize::get),
        skip: args.skip,
    };
    let result = cli.config().map_err(NotFound::from);
    match result.and_then(|config| log::log(&query, &config)) {
        Ok(log) if cli.json => Ok(json_line(&log.to_envelope(&limits))),
        Ok(log) => Ok(log.to_text(&limits).into()),
        Err(not_found) => {
            let name = args.args.iter().chain(&args.operands).next_back();
            let name = name.map(|name| name.to_string_lossy()).unwrap_or_default();
            Err(with_choices(cli, "log", not_found, &name))
        }
    }
}

fn print_blame(cli: &Cli, args: &BlameArgs) -> Result<Vec<u8>, Failure> {
    let limits = cli.limits();
    let mut args = args.clone();
    if let Some(name) = &args.name
        && lookup::is_name_before_file(&args.file, OsStr::new(name))
    {
        let name = args.file.to_string_lossy().into_owned();
        args.file = args.name.replace(name).unwrap_or_default().into();
    }
    let args = &args;
    let mut place = Place::parse(&places::undo_git_bash(&args.file));
    place.path = args
        .at
        .file(&place.path)
        .map_err(|error| Failure::new(Some("blame"), error))?;
    let query = blame::Query {
        place,
        name: args.name.clone(),
        line: args.line.map(NonZeroUsize::get),
    };
    let result = cli.config().map_err(NotFound::from);
    match result.and_then(|config| blame::blame(&query, &config)) {
        Ok(blame) if cli.json => Ok(json_line(&blame.to_envelope(&limits))),
        Ok(blame) => Ok(blame.to_text(&limits).into()),
        Err(not_found) => {
            let name = args.name.as_deref().unwrap_or_default();
            Err(with_choices(cli, "blame", not_found, name))
        }
    }
}

fn answer_note(cli: &Cli, action: &NoteAction) -> Result<Output, Failure> {
    let failed = |error| Failure::new(Some("note"), error);
    let limits = cli.limits();
    let config = cli.config().map_err(failed)?;
    if !cli.json {
        names::use_all();
    }
    let text = match action {
        NoteAction::Add {
            args,
            replace,
            line,
            session,
        } => {
            let added = add_notes(args, replace.as_deref(), *line, session.as_deref(), &config);
            let added = added.map_err(|not_found| {
                let name = args.get(1).map(|name| name.to_string_lossy());
                with_choices(cli, "note", not_found, &name.unwrap_or_default())
            })?;
            match cli.json {
                true => json_line(&added.to_envelope()),
                false => added.to_text().into(),
            }
        }
        NoteAction::List {
            paths,
            sessions,
            root,
            skip,
        } => {
            let query = notes::Query {
                sessions: sessions.clone(),
                paths: paths.clone(),
                root: root.clone(),
                skip: *skip,
            };
            let list = notes::list(&query, &config).map_err(failed)?;
            let errors = list.errors().to_vec();
            return Ok(Output::of_several(cli, errors, || match cli.json {
                true => list.to_envelope(&limits).to_json(),
                false => list.to_text(&limits),
            }));
        }
        NoteAction::Show {
            id,
            root,
            skip,
            col,
        } => {
            let col = col.map(NonZeroUsize::get);
            let shown = notes::show(id, root.as_deref(), *skip, col, &config).map_err(failed)?;
            match cli.json {
                true => json_line(&shown.to_envelope(&limits)),
                false => shown.to_text(&limits).into(),
            }
        }
        NoteAction::Rm { ids, session } => {
            let removed = notes::remove(ids, session.as_deref()).map_err(failed)?;
            match cli.json {
                true => json_line(&removed.to_envelope()),
                false => removed.to_text().into(),
            }
        }
    };
    Ok(text.into())
}

fn add_notes(
    args: &[OsString],
    replace: Option<&str>,
    line: Option<NonZeroUsize>,
    session: Option<&str>,
    config: &Config,
) -> Result<notes::Added, NotFound> {
    let usage = |message: &str| Error::new(ErrorCode::Usage, message);
    if args != ["-"] {
        let item = notes::Item {
            line: line.map(NonZeroUsize::get),
            ..notes::Item::parse(args, replace)?
        };
        return notes::add(&item, session, config);
    }
    if replace.is_some() || line.is_some() {
        let message = "with '-', 'replace' and 'line' belong to the JSON of each note";
        return Err(usage(message).into());
    }
    if io::stdin().is_terminal() {
        return Err(usage("standard input is a terminal; pass notes with <<'NOTES'").into());
    }
    let mut text = String::new();
    let read = io::stdin()
        .take(notes::MAX_INPUT + 1)
        .read_to_string(&mut text);
    read.map_err(|error| {
        let message = format!("cannot read standard input: {error}");
        Error::new(ErrorCode::Io, message)
    })?;
    if text.len() as u64 > notes::MAX_INPUT {
        return Err(usage("standard input has over 10 MB, which cannot be notes").into());
    }
    let items = notes::Item::parse_lines(&text)?;
    Ok(notes::add_lines(&items, session, config)?)
}

fn print_symbols_at(
    cli: &Cli,
    args: &[OsString],
    at: &At,
    line: Option<NonZeroUsize>,
) -> Result<Output, Failure> {
    let answers = lines::parse(args).and_then(|mut lines| {
        if line.is_some() {
            return Err(Error::new(
                ErrorCode::Usage,
                "--line selects one of several symbols, so give a name",
            ));
        }
        for line in &mut lines {
            line.path = at.file(&line.path)?;
        }
        lines::lookup(&lines, &cli.config()?)
    });
    print_answers(cli, answers, &Request::default())
}

fn print_symbols(cli: &Cli, request: &Request) -> Result<Output, Failure> {
    let answers = cli.config();
    let answers = answers.and_then(|config| lookup::lookup(request, &config));
    print_answers(cli, answers, request)
}

fn print_answers(
    cli: &Cli,
    answers: Result<Answers, Error>,
    request: &Request,
) -> Result<Output, Failure> {
    let limits = cli.limits();
    let answers = answers.map_err(|error| Failure::new(Some("symbol"), error))?;
    let code = answers.missing().next().map(|one| one.error.code);
    let code = code.map_or(ExitCode::Success, ErrorCode::exit_code);
    Ok(if cli.json {
        Output {
            stdout: (answers.to_json(request, &limits) + "\n").into(),
            stderr: String::new(),
            code,
        }
    } else {
        let missing = answers.missing();
        Output {
            stderr: missing
                .map(|one| one.to_text(request, &limits))
                .chain(request.directory_note())
                .collect(),
            stdout: answers.to_text(&limits).into(),
            code,
        }
    })
}

fn print_diff(cli: &Cli, args: &DiffArgs) -> Result<Vec<u8>, Failure> {
    let limits = cli.limits();
    let result = cli.config().map_err(diff::NotFound::from);
    let result = result.and_then(|config| diff::diff(&args.query(cli.json), &config));
    match result {
        Ok(diff) if cli.json => Ok(json_line(&diff.to_envelope(&limits))),
        Ok(diff) => Ok(diff.to_text(&limits).into()),
        Err(not_found) => {
            let error = not_found.error.clone();
            let report = if cli.json {
                let envelope = not_found.to_envelope();
                envelope.map(|envelope| envelope.to_json() + "\n")
            } else {
                Some(not_found.to_text())
            };
            Err(Failure {
                report,
                ..Failure::new(Some("diff"), error)
            })
        }
    }
}

fn answer(cli: &Cli) -> Result<Vec<u8>, Error> {
    let limits = cli.limits();
    match &cli.command {
        Command::Read(_)
        | Command::Outline { .. }
        | Command::Symbol { .. }
        | Command::Search(_)
        | Command::Diff(_)
        | Command::Log(_)
        | Command::Blame(_)
        | Command::Note { .. } => unreachable!("run() handles it"),
        Command::Bind { name, dir, force } => {
            let (Some(name), Some(dir)) = (name, dir) else {
                let all = names::all()?;
                let lines = all.iter().map(|one| format!("{}\n", line_of(one)));
                return Ok(if cli.json {
                    #[derive(serde::Serialize)]
                    struct Data {
                        names: Vec<Bound>,
                    }
                    json_line(&Envelope::success("bind", Data { names: all }))
                } else if all.is_empty() {
                    b"no names yet; 'ard bind NAME DIR' makes one\n".into()
                } else {
                    lines.collect::<String>().into()
                });
            };
            let bound = names::bind(name, dir, *force)?;
            Ok(if cli.json {
                json_line(&Envelope::success("bind", bound))
            } else {
                format!("bound {}\n", line_of(&bound)).into()
            })
        }
        Command::Unbind { name } => {
            let bound = names::unbind(name)?;
            Ok(if cli.json {
                json_line(&Envelope::success("unbind", bound))
            } else {
                format!("unbound {}\n", line_of(&bound)).into()
            })
        }
        Command::Shims { dir, check } => {
            let report = if *check {
                install::check(dir)?
            } else {
                install::install(dir)?
            };
            Ok(if cli.json {
                json_line(&Envelope::success("shims", report))
            } else {
                let state = if *check { "up to date" } else { "ready" };
                format!("{} | {state} | ard {}\n", report.dir, report.version).into()
            })
        }
        Command::Env { dir } => {
            let activation = install::activation(dir)?;
            Ok(if cli.json {
                json_line(&Envelope::success("env", activation.to_json()))
            } else {
                activation.to_shell()
            })
        }
        Command::Skills { command } => {
            let skill = skills::find(command.as_deref())?;
            Ok(if cli.json {
                json_line(&Envelope::success("skills", skill))
            } else {
                skill.text.into()
            })
        }
        Command::Exec { shims, command } => {
            let (error, code) = install::exec(shims.as_deref(), &limits, command);
            report_failure(Failure::new(Some("exec"), error), cli.json);
            exit(code);
        }
        Command::Planned(args) => Err(Error::new(
            ErrorCode::Usage,
            format!("'{}' is not implemented in this build", args[0].display()),
        )),
    }
}

fn line_of(bound: &Bound) -> String {
    let dir = reader::on_one_line(&bound.dir.to_string_lossy());
    let note = if bound.in_ash { " | also in ash" } else { "" };
    format!("@{} {dir}{note}", bound.name)
}

fn json_line<T: serde::Serialize>(envelope: &Envelope<T>) -> Vec<u8> {
    (envelope.to_json() + "\n").into()
}

enum CommandName {
    Known(Option<&'static str>),
    Mistyped(Error),
}

fn takes_value(cli: &clap::Command, arg: &OsStr) -> bool {
    let name = arg.to_str().and_then(|arg| arg.strip_prefix("--"));
    name.is_some_and(|name| {
        cli.get_arguments()
            .any(|option| option.get_long() == Some(name) && option.get_action().takes_values())
    })
}

fn is_option(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"-") && arg != "-" && arg != "--"
}

fn go_elsewhere(args: &mut Vec<OsString>) -> Result<(), Error> {
    let mut cli = None;
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        if let Some(value) = arg.as_encoded_bytes().strip_prefix(b"-C") {
            let value = unsafe { OsStr::from_encoded_bytes_unchecked(value) }.to_owned();
            let is_apart = value.is_empty();
            let dir = match is_apart {
                false => value,
                true => args.get(index + 1).cloned().ok_or_else(|| {
                    Error::new(
                        ErrorCode::Usage,
                        "-C needs a directory, as in 'ard -C DIR diff'",
                    )
                })?,
            };
            let given: Vec<OsString> = args.drain(index..=index + usize::from(is_apart)).collect();
            elsewhere::enter(names::expand_path(&dir)?.as_ref(), &given)?;
        } else if is_option(arg) {
            let cli = cli.get_or_insert_with(Cli::command);
            index += if takes_value(cli, arg) { 2 } else { 1 };
        } else if let Some(name) = names::alone(arg)
            && !names::is_beside(name)
            && args[index + 1..].iter().any(|arg| !is_option(arg))
        {
            let dir = names::directory(name)?;
            let given = [args.remove(index)];
            elsewhere::enter(&dir, &given)?;
        } else {
            break;
        }
    }
    Ok(())
}

fn name_command(args: &mut Vec<OsString>) -> CommandName {
    let cli = Cli::command();
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        if is_option(arg) {
            index += if takes_value(&cli, arg) { 2 } else { 1 };
            continue;
        }
        let mut names = COMMANDS.into_iter().chain(PLANNED);
        if let Some(name) = names.find(|name| arg == name) {
            return CommandName::Known(Some(name));
        }
        if let Some(error) = mistyped_command(arg) {
            return CommandName::Mistyped(error);
        }
        args.insert(index, "read".into());
        return CommandName::Known(Some("read"));
    }
    let asks_about_ard = args[1..].iter().any(|arg| {
        ["-h", "--help", "-V", "--version"]
            .iter()
            .any(|name| arg == name)
    });
    if !asks_about_ard && digest::stdin::is_fed() {
        args.insert(1, "read".into());
        args.push("-".into());
        return CommandName::Known(Some("read"));
    }
    CommandName::Known(None)
}

fn mistyped_command(arg: &OsStr) -> Option<Error> {
    let name = arg.to_str()?;
    let other = habits::other_name(name).map(str::to_owned);
    let command = other.or_else(|| {
        let command = similar::closest(name, COMMANDS.into_iter().chain(PLANNED))?;
        Some(format!("ard {command}"))
    })?;
    let missing = std::fs::symlink_metadata(name).err()?;
    (missing.kind() == io::ErrorKind::NotFound).then(|| {
        Error::new(
            ErrorCode::Io,
            format!("no file or command is called '{name}'; did you mean '{command}'?"),
        )
    })
}

fn wants_json(args: &[OsString]) -> bool {
    let options = args.iter().skip(1).take_while(|arg| *arg != "--");
    options
        .map(OsString::as_os_str)
        .any(|arg| arg == OsStr::new("--json"))
}

fn with_directory_first(args: &[OsString]) -> Option<String> {
    let is_number = |arg: &OsString| arg.to_str().is_some_and(|arg| arg.parse::<usize>().is_ok());
    let end = args.iter().position(|arg| arg == "--");
    let before = &args[..end.unwrap_or(args.len())];
    let is_directory = |index: &usize| {
        let next = || before.get(index + 1).is_some_and(|dir| !is_number(dir));
        let joined = before[*index]
            .to_str()
            .and_then(|arg| arg.strip_prefix("-C"));
        joined.is_some_and(|dir| match dir.is_empty() {
            true => next(),
            false => dir.parse::<usize>().is_err(),
        })
    };
    let at = (1..before.len()).find(is_directory)?;
    let (dir, count) = match before[at].to_str()?.strip_prefix("-C")? {
        "" => (before[at + 1].clone(), 2),
        dir => (dir.into(), 1),
    };
    let rest = args[1..at].iter().chain(&args[at + count..]).cloned();
    let words = [OsString::from("ard"), "-C".into(), dir];
    command_line(&words.into_iter().chain(rest).collect::<Vec<_>>())
}

fn report_parse_error(
    error: &clap::Error,
    command: Option<&'static str>,
    args: &[OsString],
    json: bool,
) -> ExitCode {
    match error.kind() {
        ErrorKind::DisplayHelp => {
            return emit(io::stdout(), skills::of(command).text, ExitCode::Success);
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand if !json => {
            return emit(io::stderr(), skills::of(command).text, ExitCode::Error);
        }
        _ => {}
    }
    let mut text = error.render().to_string();
    if command == Some("read") && text.contains("cannot be used multiple times") {
        let hint =
            "\n\n  tip: to read several places at once, use 'ard read a.rs:10-40,80-95 b.rs:5-9'";
        let end = text.find("\n\n").unwrap_or(text.len());
        text.insert_str(end, hint);
    }
    if command == Some("note") && text.contains("unexpected argument '-") {
        let end = text.find("\n\n").unwrap_or(text.len());
        text.insert_str(
            end,
            "\n\n  tip: put '--' before a text that starts with '-'",
        );
    }
    let mut option = text.split('\'').skip(1).step_by(2);
    let is_directory = match command {
        Some("search") => {
            text.starts_with("error: invalid value") && text.contains("--context <N>")
        }
        _ => option.any(|option| option == "-C"),
    };
    if is_directory && let Some(command) = with_directory_first(args) {
        let hint = format!("\n\n  tip: -C DIR comes before the command; use: {command}");
        let end = text.find("\n\n").unwrap_or(text.len());
        text.insert_str(end, &hint);
    }
    if let Some(start) = text.find("\n\n  tip: to pass '") {
        let end = text[start + 2..].find("\n\n");
        let end = end.map_or(text.len(), |length| start + 2 + length);
        let hint = match command {
            Some("search") => "\n\n  tip: put '--' before a pattern that starts with '-'",
            _ => "",
        };
        text.replace_range(start..end, hint);
    }
    if !error.use_stderr() {
        return emit(io::stdout(), &text, ExitCode::Success);
    }
    if !json {
        return emit(io::stderr(), &text, ExitCode::Error);
    }
    let message = text.strip_prefix("error: ").unwrap_or(&text);
    let message = message.split("\n\nUsage:").next().unwrap_or(message);
    let message = message
        .split("\n\nFor more information")
        .next()
        .unwrap_or(message);
    let error = Error::new(ErrorCode::Usage, message.trim());
    report_failure(Failure::new(command, error), json)
}

fn report_failure(failure: Failure, json: bool) -> ExitCode {
    let code = failure.error.code.exit_code();
    if json {
        let envelope = || Envelope::failure(failure.command, failure.error).to_json() + "\n";
        emit(io::stdout(), failure.report.unwrap_or_else(envelope), code)
    } else {
        let message = || format!("error: {}\n", names::in_message(&failure.error.to_string()));
        emit(io::stderr(), failure.report.unwrap_or_else(message), code)
    }
}

fn emit(mut stream: impl Write, text: impl AsRef<[u8]>, code: ExitCode) -> ExitCode {
    match stream
        .write_all(text.as_ref())
        .and_then(|()| stream.flush())
    {
        Ok(()) => code,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => code,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: cannot write output: {error}");
            ExitCode::Error
        }
    }
}
