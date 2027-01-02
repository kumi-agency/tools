mod skills;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use aed::names;
use aed::problem::Problem;
use aed::report;
use aed::run::{self, Command, Request, Response};
use aed::script::{Count, DEFAULT_MARK, Edit, Form, Op, Search, Target, Written};
use clap::Parser;
use clap::error::ErrorKind;

#[derive(Parser)]
#[command(about = "Edit files by exact text, all or nothing")]
#[command(
    version,
    arg_required_else_help = true,
    disable_help_subcommand = true,
    override_usage = "aed COMMAND [OPTIONS] FILE..."
)]
struct Cli {
    #[command(subcommand)]
    command: Subcommand,

    #[arg(help = "Print the result as one JSON object")]
    #[arg(long, global = true)]
    json: bool,

    #[arg(
        help = "Allow files in this directory only, instead of the current one and those of names such as @lib"
    )]
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,

    #[arg(help = "Allow lock files and generated files")]
    #[arg(long, global = true)]
    allow_generated: bool,

    #[arg(help = "Encoding of files that are not UTF-8 or UTF-16, such as gbk")]
    #[arg(long, global = true, value_name = "NAME")]
    encoding: Option<String>,

    #[arg(help = "Characters of changes to show [env: AED_MAX_CHARS] [default: 2000]")]
    #[arg(long, global = true, value_name = "N")]
    max_chars: Option<usize>,
}

#[derive(clap::Args)]
struct Input {
    #[arg(help = "Files that the edits are for")]
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,

    #[arg(help = "The same as FILE")]
    #[arg(long = "file", value_name = "FILE")]
    more_files: Vec<PathBuf>,

    #[arg(help = "What directives start with, if '@@ ' is part of the text")]
    #[arg(long, value_name = "MARK", default_value = DEFAULT_MARK)]
    mark: String,
}

#[derive(clap::Subcommand)]
enum Subcommand {
    #[command(about = "Make the edits given on standard input")]
    #[command(override_usage = "aed apply [OPTIONS] FILE... <<'AED'")]
    Apply(Input),
    #[command(about = "Show what 'apply' would do, without writing")]
    #[command(override_usage = "aed diff [OPTIONS] FILE... <<'AED'")]
    Diff(Input),
    #[command(about = "Correct the edits of a command that failed, and make all of them")]
    #[command(override_usage = "aed retry [OPTIONS] ID FILE... <<'AED'")]
    Retry {
        #[arg(help = "What the failed command has printed")]
        id: String,
        #[command(flatten)]
        input: Input,
    },
    #[command(about = "Take back a change")]
    #[command(override_usage = "aed undo [OPTIONS] ID FILE...")]
    Undo {
        #[arg(help = "What the change has printed")]
        id: String,
        #[arg(help = "The files that it has changed")]
        #[arg(value_name = "FILE")]
        files: Vec<PathBuf>,
    },
    #[command(about = "Replace one short text")]
    #[command(override_usage = "aed replace [OPTIONS] OLD NEW FILE...")]
    Replace {
        #[arg(help = "Text to replace")]
        old: String,
        #[arg(help = "New text")]
        new: String,
        #[arg(help = "Files to change")]
        #[arg(value_name = "FILE")]
        files: Vec<PathBuf>,
        #[arg(help = "The same as FILE")]
        #[arg(long = "file", value_name = "FILE")]
        more_files: Vec<PathBuf>,
        #[arg(help = "Number of matches, in all files together")]
        #[arg(long, value_name = "N", conflicts_with = "all")]
        count: Option<usize>,
        #[arg(help = "Replace every match")]
        #[arg(long)]
        all: bool,
        #[arg(help = "OLD is a regular expression, and $1 in NEW is a group")]
        #[arg(short = 'E', long = "regex")]
        regex: bool,
    },
    #[command(about = "Give a file the content on standard input, whether it is new or not")]
    #[command(override_usage = "aed write [OPTIONS] FILE <<'AED'")]
    Write {
        #[arg(help = "The file")]
        #[arg(value_name = "FILE")]
        file: PathBuf,
        #[arg(help = "Allow standard input to be empty, which empties the file")]
        #[arg(long)]
        empty: bool,
    },
    #[command(about = "Rename a word in files and directories")]
    #[command(override_usage = "aed rename [OPTIONS] OLD NEW PATH...")]
    Rename {
        #[arg(help = "The word to replace, wherever it stands as a whole")]
        old: String,
        #[arg(help = "The new word")]
        new: String,
        #[arg(help = "Files, and directories with all that is in them")]
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,
        #[arg(help = "Show the new lines, without writing")]
        #[arg(long, alias = "dry-run")]
        preview: bool,
    },
    #[command(about = "Print the skill of a command, or that of the whole program")]
    #[command(alias = "help")]
    Skills {
        #[arg(help = "The command [default: the program as a whole]")]
        command: Option<String>,
    },
}

fn command_of(args: &[OsString]) -> Option<(&str, &[OsString])> {
    const WITH_VALUE: [&str; 3] = ["--root", "--encoding", "--max-chars"];
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        let arg = arg.to_str()?;
        if !arg.starts_with('-') {
            return Some((arg, &args[index + 1..]));
        }
        index += 1 + usize::from(WITH_VALUE.contains(&arg));
    }
    None
}

fn how_to_create(rest: &[OsString]) -> Problem {
    let is_file = |arg: &&OsString| !arg.to_string_lossy().starts_with('-');
    let files: Vec<OsString> = rest.iter().filter(is_file).cloned().collect();
    let shown = |file: &OsString| file.to_string_lossy().into_owned();
    let mut command: Vec<OsString> = vec!["aed".into(), "apply".into()];
    command.extend(files.iter().cloned());
    if files.is_empty() {
        command.push("FILE".into());
    }
    let command = ard::resume::command_line(&command);
    let command = command.unwrap_or_else(|| "aed apply FILE".to_owned());
    let edits = match files.as_slice() {
        [] | [_] => "@@ create\ncontent of the new file\n".to_owned(),
        files => {
            let files = files.iter().map(shown);
            let edits = files.map(|file| format!("@@ file {file}\n@@ create\ncontent of {file}\n"));
            edits.collect()
        }
    };
    let there = files.iter().find(|file| Path::new(file).exists());
    let there = there.map_or(String::new(), |file| {
        format!(
            "; {} is there already, so change it with other edits",
            shown(file)
        )
    });
    Problem::usage(format!(
        "there is no 'aed create': 'aed apply' makes new files as well{there}\n{command} <<'AED'\n{edits}AED"
    ))
}

const COMMANDS: [(&str, usize); 7] = [
    ("apply", 0),
    ("diff", 0),
    ("retry", 1),
    ("undo", 1),
    ("replace", 2),
    ("write", 0),
    ("rename", 2),
];

fn for_place(args: &[OsString]) -> Option<Problem> {
    const WITH_VALUE: [&str; 6] = [
        "--root",
        "--encoding",
        "--max-chars",
        "--count",
        "--mark",
        "--file",
    ];
    let mut place: Option<OsString> = None;
    let mut verb: Option<(&str, usize)> = None;
    let mut words: Vec<OsString> = Vec::new();
    let mut is_after_dashes = false;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        let text = arg.to_string_lossy();
        if is_after_dashes {
            words.push(arg.clone());
        } else if text == "--" {
            is_after_dashes = true;
            words.push(arg.clone());
        } else if let Some(dir) = text.strip_prefix("-C").filter(|_| place.is_none()) {
            place = Some(match dir {
                "" => rest.next()?.clone(),
                dir => dir.into(),
            });
        } else if WITH_VALUE.contains(&&*text) {
            words.extend([arg.clone(), rest.next()?.clone()]);
        } else if verb.is_none() && !text.starts_with('-') {
            if text.starts_with('@') && place.is_none() {
                place = Some(arg.clone());
                continue;
            }
            let found = COMMANDS.iter().find(|(name, _)| *name == text)?;
            verb = Some(*found);
        } else {
            words.push(arg.clone());
        }
    }
    let ((verb, before), place) = (verb?, place?);
    let is_name = names::split(Path::new(&place)).is_some();
    if !is_name && !Path::new(&place).is_dir() {
        return None;
    }
    let mut command: Vec<OsString> = vec!["aed".into(), verb.into()];
    if !is_name {
        command.extend(["--root".into(), place.clone()]);
    }
    let mut left = before;
    let mut takes_value = false;
    let mut is_after_dashes = false;
    for word in words {
        let text = word.to_string_lossy();
        let is_value = std::mem::replace(&mut takes_value, false);
        let is_option = !is_after_dashes && text.starts_with('-');
        if is_value || is_option {
            takes_value = !is_value && WITH_VALUE.contains(&&*text);
            is_after_dashes |= text == "--";
        } else if left > 0 {
            left -= 1;
        } else if !Path::new(&word).is_absolute() && !text.starts_with('@') {
            command.push(names::slashed(&Path::new(&place).join(&word)).into());
            continue;
        }
        command.push(word);
    }
    let command = ard::resume::command_line(&command)?;
    let input = match verb {
        "apply" | "diff" | "retry" | "write" => " <<'AED'",
        _ => "",
    };
    Some(Problem::usage(format!(
        "aed has no option for a directory, which is part of the path\nuse: {command}{input}"
    )))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let command = command_of(&args);
    let is_json = std::env::args_os()
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--json");
    if let Some(("create", rest)) = command {
        return print(&refused(&how_to_create(rest), is_json));
    }
    let skill = || skills::of(command.map(|(command, _)| command)).text;
    let parsed = Cli::try_parse_from(&args).or_else(|error| match marked_texts(&args) {
        Some(args) if error.kind() == ErrorKind::UnknownArgument => {
            Cli::try_parse_from(args).map_err(|_| error)
        }
        _ => Err(error),
    });
    let response = match parsed {
        Ok(Cli {
            command: Subcommand::Skills { command },
            ..
        }) => match skills::find(command.as_deref()) {
            Ok(skill) if is_json => said(report::other_json("skills", &skill) + "\n"),
            Ok(skill) => said(skill.text),
            Err(problem) => refused(&problem, is_json),
        },
        Ok(cli) => match request(cli) {
            Ok(request) => run::run(&request),
            Err((problem, is_json)) => refused(&problem, is_json),
        },
        Err(error) => {
            match error.kind() {
                ErrorKind::DisplayHelp => return print(&said(skill())),
                ErrorKind::DisplayVersion => {
                    let _ = error.print();
                    return ExitCode::SUCCESS;
                }
                ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                    return print(&Response {
                        out: String::new(),
                        error: skill(),
                        exit: 2,
                    });
                }
                _ => {}
            }
            if let Some(problem) = for_place(&args) {
                return print(&refused(&problem, is_json));
            }
            let message = error.to_string();
            let message = message.trim().strip_prefix("error: ").unwrap_or(&message);
            refused(&Problem::usage(message.trim()), is_json)
        }
    };
    print(&response)
}

fn said(text: String) -> Response {
    Response {
        out: text,
        error: String::new(),
        exit: 0,
    }
}

fn print(response: &Response) -> ExitCode {
    let _ = io::stdout().write_all(response.out.as_bytes());
    let _ = io::stderr().write_all(response.error.as_bytes());
    ExitCode::from(response.exit)
}

fn is_file(path: &Path) -> bool {
    path.exists() || names::split(path).is_some()
}

fn marked_texts(args: &[OsString]) -> Option<Vec<OsString>> {
    const WITH_VALUE: [&str; 5] = ["--count", "--file", "--root", "--encoding", "--max-chars"];
    const WITHOUT: [&str; 5] = ["--all", "--regex", "-E", "--json", "--allow-generated"];
    let start = args.iter().position(|arg| arg == "replace")? + 1;
    let (mut before, mut texts) = (args[..start].to_vec(), Vec::new());
    let mut has_file = false;
    let mut rest = args[start..].iter();
    while let Some(arg) = rest.next() {
        let text = arg.to_string_lossy();
        let name = text.split_once('=').map(|(name, _)| name);
        if text == "--" {
            return None;
        } else if WITH_VALUE.contains(&&*text) {
            has_file |= text == "--file";
            before.extend([arg.clone(), rest.next()?.clone()]);
        } else if WITHOUT.contains(&&*text) || name.is_some_and(|name| WITH_VALUE.contains(&name)) {
            has_file |= name == Some("--file");
            before.push(arg.clone());
        } else {
            texts.push(arg.clone());
        }
    }
    let files = texts.get(2..)?;
    if (files.is_empty() && !has_file) || !files.iter().all(|file| is_file(Path::new(file))) {
        return None;
    }
    before.push("--".into());
    before.extend(texts);
    Some(before)
}

fn refused(problem: &Problem, is_json: bool) -> Response {
    let exit = problem.code.exit() as u8;
    if is_json {
        return Response {
            out: report::failure_json(None, None, problem) + "\n",
            error: String::new(),
            exit,
        };
    }
    Response {
        out: String::new(),
        error: format!("nothing written, exit {exit}\n{problem}\n"),
        exit,
    }
}

fn request(cli: Cli) -> Result<Request, (Problem, bool)> {
    let is_json = cli.json;
    let fail = |message: String| (Problem::usage(message), is_json);
    let max_chars = match (cli.max_chars, std::env::var_os("AED_MAX_CHARS")) {
        (Some(max_chars), _) => max_chars,
        (None, None) => report::DEFAULT_MAX_CHARS,
        (None, Some(value)) => {
            let number = value.to_str().and_then(|value| value.trim().parse().ok());
            number.ok_or_else(|| fail("AED_MAX_CHARS is no number".to_owned()))?
        }
    };
    let mut mark = DEFAULT_MARK.to_owned();
    let mut edits = None;
    let mut given_id = None;
    let mut names = None;
    let mut is_preview = false;
    let mut may_be_empty = false;
    let (command, files, more_files) = match cli.command {
        Subcommand::Apply(input) => {
            mark = input.mark;
            (Command::Apply, input.files, input.more_files)
        }
        Subcommand::Diff(input) => {
            mark = input.mark;
            (Command::Diff, input.files, input.more_files)
        }
        Subcommand::Retry { id, input } => {
            mark = input.mark;
            given_id = Some(id);
            (Command::Retry, input.files, input.more_files)
        }
        Subcommand::Undo { id, files } => {
            given_id = Some(id);
            (Command::Undo, files, Vec::new())
        }
        Subcommand::Replace {
            old,
            new,
            files,
            more_files,
            count,
            all,
            regex,
        } => {
            if old.is_empty() {
                return Err(fail("the text to replace is empty".to_owned()));
            }
            if let [last] = files.as_slice()
                && !is_file(last)
                && Path::new(&old).exists()
            {
                return Err(fail(format!(
                    "the files come last: aed replace OLD NEW {old}"
                )));
            }
            let count = match count {
                Some(0) => return Err(fail("--count has to be 1 or more".to_owned())),
                Some(count) => Count::Exactly(count),
                None if all => Count::All,
                None => Count::Exactly(1),
            };
            let lines = |text: &str| -> Vec<String> {
                if text.is_empty() {
                    return Vec::new();
                }
                text.split('\n').map(str::to_owned).collect()
            };
            let search = Search {
                count,
                scope: None,
                text: lines(&old),
                is_whole: false,
                is_last: false,
            };
            let new = lines(&new);
            let written = Written {
                keyword: if regex { "regex" } else { "replace" }.to_owned(),
                argument: match count {
                    Count::Exactly(1) => String::new(),
                    Count::Exactly(count) => count.to_string(),
                    Count::All => "all".to_owned(),
                },
                parts: vec![
                    (String::new(), search.text.clone()),
                    ("with".to_owned(), new.clone()),
                ],
                form: Form::default(),
            };
            edits = Some(vec![Edit {
                index: 1,
                line: 0,
                target: Target::Every,
                op: if regex {
                    Op::Regex(search, new)
                } else {
                    Op::Replace(search, new)
                },
                written,
            }]);
            (Command::Replace, files, more_files)
        }
        Subcommand::Write { file, empty } => {
            may_be_empty = empty;
            (Command::Write, vec![file], Vec::new())
        }
        Subcommand::Rename {
            old,
            new,
            paths,
            preview,
        } => {
            names = Some([old, new]);
            is_preview = preview;
            (Command::Rename, paths, Vec::new())
        }
        Subcommand::Skills { .. } => unreachable!("it has no request"),
    };
    Ok(Request {
        command,
        id: given_id,
        files: files.into_iter().chain(more_files).collect(),
        given: Vec::new(),
        is_preview,
        may_be_empty,
        edits,
        mark,
        root: cli.root,
        allows_generated: cli.allow_generated,
        encoding: cli.encoding,
        max_chars,
        is_json,
        names,
    })
}
