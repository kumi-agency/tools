use std::ffi::{OsStr, OsString};
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

use arc::config::check_name;
use arc::names::{JobName, LogName, RemotePath, new_job};
use ash::config::{parse_duration, parse_limit};
use clap::{Arg, Command, CommandFactory, Parser};

#[derive(Parser)]
#[command(about = "Run commands and move files on other machines, for AI agents")]
#[command(
    name = "arc",
    version = arc::model::VERSION,
    arg_required_else_help = true,
    disable_help_subcommand = true,
    override_usage = "arc COMMAND [OPTIONS]"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Subcommand,

    #[arg(help = "Print the result as one JSON object")]
    #[arg(long, global = true)]
    pub json: bool,

    #[arg(help = "Characters shown of one job [default: 8000]")]
    #[arg(long, global = true, value_name = "N", value_parser = parse_limit)]
    pub max_chars: Option<NonZeroUsize>,

    #[arg(
        help = "Jobs belong to this session [env: ARC_SESSION, ASH_SESSION] [default: that of Claude Code or of the Git worktree]"
    )]
    #[arg(long, global = true, value_name = "ID")]
    pub session: Option<String>,
}

#[derive(clap::Subcommand)]
pub enum Subcommand {
    #[command(about = "Run a command on a node, or on several at once")]
    #[command(
        override_usage = "arc run -n NODE [OPTIONS] -- PROGRAM [ARGUMENT]...\narc run -n NODE [OPTIONS] 'COMMAND LINE'\narc run -n NODE [OPTIONS] --shell 'TEXT'\narc run -n NODE [OPTIONS] --script FILE [-- ARGUMENT...]"
    )]
    Run(RunArgs),
    #[command(about = "Start a command that goes on until it is stopped, such as a server")]
    #[command(
        override_usage = "arc start [OPTIONS] NODE:NAME -- PROGRAM [ARGUMENT]...\narc start [OPTIONS] NODE:NAME 'COMMAND LINE'\narc start [OPTIONS] NODE:NAME --shell 'TEXT'\narc start [OPTIONS] NODE:NAME --script FILE [-- ARGUMENT...]"
    )]
    Start(StartArgs),
    #[command(about = "Wait for the end of jobs, and print what has come of them")]
    #[command(override_usage = "arc wait [OPTIONS] JOB...")]
    Wait(WaitArgs),
    #[command(about = "Print the log of a job")]
    #[command(override_usage = "arc log [OPTIONS] JOB[:START-END]")]
    Log(LogArgs),
    #[command(about = "Stop jobs and everything that they have started")]
    #[command(override_usage = "arc stop [OPTIONS] JOB...\narc stop [OPTIONS] NODE --all")]
    Stop(StopArgs),
    #[command(about = "Show whether nodes answer, and what runs there")]
    #[command(override_usage = "arc status [OPTIONS] [NODE]\narc status [OPTIONS] JOB")]
    Status(StatusArgs),
    #[command(about = "Copy what has changed in a directory, or a single file, to a node")]
    #[command(override_usage = "arc push [OPTIONS] PATH NODE:PATH")]
    Push(PushArgs),
    #[command(about = "Copy a file or a directory from a node to this machine")]
    #[command(override_usage = "arc pull [OPTIONS] NODE:PATH PATH")]
    Pull(PullArgs),
    #[command(about = "Let a port of this machine lead to one of a node")]
    #[command(
        override_usage = "arc forward -n NODE [OPTIONS] [LOCAL:]PORT\narc forward -n NODE [OPTIONS] LOCAL:HOST:PORT\narc forward --list\narc forward --stop LOCAL...\narc forward --stop --all"
    )]
    Forward(ForwardArgs),
    #[command(about = "Add, remove and list the machines that arc knows")]
    #[command(
        subcommand,
        override_usage = "arc node add [OPTIONS] NAME SSH_DESTINATION\narc node ls\narc node refresh [OPTIONS] NAME\narc node doctor NAME\narc node rm [OPTIONS] NAME"
    )]
    Node(NodeCommand),
    #[command(about = "Renew these tools here and the runners of all nodes, or go back")]
    #[command(override_usage = "arc upgrade [OPTIONS] [NODE]...\narc upgrade --back [NODE]...")]
    Upgrade(UpgradeArgs),
    #[command(about = "Print the skill of a command, or that of the whole program")]
    #[command(alias = "help")]
    Skills {
        #[arg(help = "The command [default: the program as a whole]")]
        command: Option<String>,
    },
    #[command(about = "What `ssh` starts on a node")]
    #[command(hide = true)]
    Runner {
        #[arg(long, required = true)]
        stdio: bool,
        #[arg(help = "Whether jobs start in this connection")]
        #[arg(long)]
        jobs: bool,
    },
}

impl Subcommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Run(_) => "run",
            Self::Start(_) => "start",
            Self::Wait(_) => "wait",
            Self::Log(_) => "log",
            Self::Stop(_) => "stop",
            Self::Status(_) => "status",
            Self::Push(_) => "push",
            Self::Pull(_) => "pull",
            Self::Forward(_) => "forward",
            Self::Node(_) => "node",
            Self::Upgrade(_) => "upgrade",
            Self::Skills { .. } => "skills",
            Self::Runner { .. } => "runner",
        }
    }
}

#[derive(clap::Args)]
pub struct RunArgs {
    #[arg(
        help = "The command: a program and its arguments after `--`, or a whole command line as one argument without `--`"
    )]
    #[arg(value_name = "COMMAND")]
    pub command: Vec<OsString>,

    #[command(flatten)]
    pub nodes: NodesArgs,

    #[command(flatten)]
    pub place: PlaceArgs,

    #[arg(
        help = "Return after this time even if the command still runs, which then goes on [default: 15s]"
    )]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub detach_after: Option<Duration>,

    #[arg(
        help = "End the command after this time, such as 90s, 10m or 1h, and never with 0 [default: 30m]"
    )]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub timeout: Option<Duration>,

    #[arg(help = "Exit code 0 stays, even if the tests or the build in the command have failed")]
    #[arg(long)]
    pub allow_failures: bool,

    #[arg(help = "Print the whole output as it came, with colours and without a limit")]
    #[arg(long, conflicts_with = "json")]
    pub raw: bool,

    #[command(flatten)]
    pub total: TotalArgs,
}

#[derive(clap::Args)]
#[command(about = "The nodes that a command runs on, and how")]
pub struct NodesArgs {
    #[arg(help = "Run on this node. Can be repeated, for several at once")]
    #[arg(short = 'n', long = "node", value_name = "NODE", value_parser = parse_node)]
    pub node: Vec<String>,

    #[arg(
        help = "Run on every node with this tag. Can be repeated, for those that have all of them"
    )]
    #[arg(long, value_name = "TAG", value_parser = parse_tag, conflicts_with = "node")]
    pub tag: Vec<String>,

    #[arg(help = "Run on every node")]
    #[arg(long, conflicts_with_all = ["node", "tag"])]
    pub all: bool,

    #[arg(help = "So many nodes at the same time [default: 4]")]
    #[arg(short = 'j', value_name = "N", value_parser = parse_limit)]
    pub at_once: Option<NonZeroUsize>,

    #[arg(help = "After a failure on one node, end the command on the others")]
    #[arg(long)]
    pub fail_fast: bool,

    #[arg(help = "Nodes that do not answer do not change the exit code, unless none does")]
    #[arg(long)]
    pub skip_offline: bool,
}

#[derive(clap::Args)]
pub struct TotalArgs {
    #[arg(help = "Characters shown of all jobs together [default: 24000]")]
    #[arg(long, value_name = "N", value_parser = parse_limit)]
    pub max_total_chars: Option<NonZeroUsize>,
}

#[derive(clap::Args)]
#[command(about = "Where a command runs, and one of the ways to write it")]
pub struct PlaceArgs {
    #[arg(
        help = "Run in this directory of the node, such as api, @ or '~/api'. A relative path counts from its workdir [default: the workdir]"
    )]
    #[arg(short = 'C', value_name = "DIR")]
    pub dir: Option<OsString>,

    #[arg(help = "Let the shell of the node, `sh -c`, run this text")]
    #[arg(long, value_name = "TEXT", conflicts_with = "command")]
    pub shell: Option<OsString>,

    #[arg(
        help = "Run this script of this machine there, or the one on the standard input with `-`. The arguments for it stand after `--`"
    )]
    #[arg(long, value_name = "FILE", conflicts_with = "shell")]
    pub script: Option<PathBuf>,

    #[arg(
        help = "Read variables for the command from this file of the node, can be repeated. A relative path counts from the workdir"
    )]
    #[arg(long = "env-file", value_name = "PATH")]
    pub env_files: Vec<OsString>,

    #[arg(help = "Run even if a push from elsewhere has replaced yours there")]
    #[arg(long)]
    pub any_source: bool,
}

#[derive(clap::Args)]
pub struct StartArgs {
    #[arg(help = "The node, and a name that stands for the job from now on")]
    #[arg(value_name = "NODE:NAME", value_parser = new_job)]
    pub job: (String, String),

    #[arg(help = "The command, in the same forms as for `arc run`")]
    #[arg(value_name = "COMMAND")]
    pub command: Vec<OsString>,

    #[command(flatten)]
    pub place: PlaceArgs,

    #[arg(help = "Wait until something accepts connections on this port of the node")]
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub wait_port: Option<u16>,

    #[arg(
        help = "Wait until this address on the node answers with 2xx or 3xx, such as http://127.0.0.1:3000/health"
    )]
    #[arg(long, value_name = "URL")]
    pub wait_http: Option<String>,

    #[arg(help = "Wait for a line of the output that matches this regular expression")]
    #[arg(long, value_name = "REGEX")]
    pub wait_pattern: Option<String>,

    #[arg(
        help = "Return after this time even if it is not ready, which then goes on [default: 30s]"
    )]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub wait_timeout: Option<Duration>,

    #[arg(help = "End the command after this time [default: never]")]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub timeout: Option<Duration>,
}

#[derive(clap::Args)]
pub struct WaitArgs {
    #[arg(help = "As in linux#12 or linux:api-srv")]
    #[arg(value_name = "JOB", required = true)]
    pub jobs: Vec<String>,

    #[arg(help = "The job of this request, of which arc has never learned the number")]
    #[arg(long, value_name = "ID")]
    pub request: Option<String>,

    #[arg(
        help = "Return after this time even if they still run, and never with 0 [default: 110s]"
    )]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub timeout: Option<Duration>,

    #[arg(help = "Print the whole output as it came, with colours and without a limit")]
    #[arg(long, conflicts_with = "json")]
    pub raw: bool,

    #[command(flatten)]
    pub total: TotalArgs,
}

#[derive(clap::Args)]
pub struct LogArgs {
    #[arg(
        help = "The job and the lines to print, as in linux#12, linux:api-srv or linux#12:22-240"
    )]
    #[arg(value_name = "JOB", value_parser = LogName::parse)]
    pub log: LogName,

    #[arg(help = "Print only the last lines")]
    #[arg(long, value_name = "N", value_parser = parse_limit)]
    pub tail: Option<NonZeroUsize>,

    #[arg(help = "Print the log as it was written, with colours and without a limit")]
    #[arg(long, conflicts_with = "json")]
    pub raw: bool,
}

#[derive(clap::Args)]
pub struct StopArgs {
    #[arg(help = "As in linux#12 or linux:api-srv, or a node with `--all`")]
    #[arg(value_name = "JOB", required = true)]
    pub jobs: Vec<String>,

    #[arg(help = "Stop every job of this session on the node")]
    #[arg(long)]
    pub all: bool,

    #[arg(help = "Time to clean up before it is killed [default: 5s]")]
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    pub grace: Option<Duration>,

    #[arg(help = "Also a job of another session")]
    #[arg(long, conflicts_with = "all")]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct StatusArgs {
    #[arg(help = "Only this node, or only this job, as in linux#12")]
    #[arg(value_name = "NODE")]
    pub what: Option<String>,

    #[arg(help = "Also the jobs of other sessions")]
    #[arg(long)]
    pub all_sessions: bool,
}

#[derive(clap::Args)]
pub struct PushArgs {
    #[arg(
        help = "The directory or the file here. @NAME and @NAME/PATH start at a directory that `ash bind` has given this name"
    )]
    #[arg(value_name = "PATH")]
    pub from: PathBuf,

    #[arg(
        help = "The node, and the directory or the file there. A relative path counts from the workdir of the node. @NAME is a directory there of its own for the one here that has this name, and @ for the repository or jj workspace you are in"
    )]
    #[arg(value_name = "NODE:PATH", value_parser = RemotePath::parse)]
    pub to: RemotePath,

    #[arg(
        help = "Also push ignored files that match this pattern, written like a line of .gitignore. Can be repeated"
    )]
    #[arg(long, value_name = "PATTERN")]
    pub include: Vec<String>,

    #[arg(
        help = "Leave out files that match this pattern, even if --include has them. Can be repeated"
    )]
    #[arg(long, value_name = "PATTERN")]
    pub exclude: Vec<String>,

    #[arg(help = "Only print what would change")]
    #[arg(long)]
    pub dry_run: bool,

    #[arg(
        help = "Replace and delete files there even if they were changed on the node, or came from another directory or machine"
    )]
    #[arg(long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct PullArgs {
    #[arg(
        help = "The node, and the file or the directory there. A relative path counts from the workdir of the node, and @NAME, or @ alone, is the directory that `arc push` calls so"
    )]
    #[arg(value_name = "NODE:PATH", value_parser = RemotePath::parse)]
    pub from: RemotePath,

    #[arg(
        help = "Where to put it here. If it is a file and this is a directory, it goes into that. @NAME and @NAME/PATH start at a directory that `ash bind` has given this name"
    )]
    #[arg(value_name = "PATH")]
    pub to: PathBuf,

    #[arg(help = "Replace files here even if they are not from an earlier pull")]
    #[arg(long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct ForwardArgs {
    #[arg(
        help = "The port of the node, and before it the one here if it is another one. 0 stands for any that is free. With a host between them, the node connects to that one"
    )]
    #[arg(value_name = "[LOCAL:][HOST:]PORT")]
    pub routes: Vec<String>,

    #[arg(short = 'n', long = "node", value_name = "NODE", value_parser = parse_node)]
    pub node: Option<String>,

    #[arg(
        help = "Listen at this address of this machine, so that others can reach the port as well [default: localhost only]"
    )]
    #[arg(long, value_name = "ADDRESS")]
    pub listen: Option<IpAddr>,

    #[arg(help = "List the forwards that are there")]
    #[arg(long, conflicts_with_all = ["routes", "node", "listen", "stop", "all", "force"])]
    pub list: bool,

    #[arg(help = "End the forwards that have these ports here")]
    #[arg(long, conflicts_with_all = ["node", "listen"])]
    pub stop: bool,

    #[arg(help = "End every forward of this session")]
    #[arg(long, requires = "stop", conflicts_with = "routes")]
    pub all: bool,

    #[arg(help = "Also end one of another session")]
    #[arg(long, requires = "stop", conflicts_with = "all")]
    pub force: bool,
}

pub fn parse_job(text: &str) -> Result<JobName, arc::model::Error> {
    JobName::parse(text).map_err(arc::model::Error::usage)
}

#[derive(clap::Subcommand)]
pub enum NodeCommand {
    #[command(about = "Check a machine, install the runner there and give it a name")]
    Add(NodeAddArgs),
    #[command(about = "Forget a machine")]
    Rm(NodeRmArgs),
    #[command(about = "List the machines, without a connection to them")]
    Ls,
    #[command(about = "Read the variables of the login shell again, as after a change of PATH")]
    Refresh(NodeRefreshArgs),
    #[command(
        about = "Check everything that a job needs: the login, the runner, the variables, and whether jobs outlive the connection"
    )]
    Doctor {
        #[arg(help = "The node")]
        #[arg(value_name = "NAME", value_parser = parse_node)]
        name: String,
    },
}

#[derive(clap::Args)]
pub struct NodeAddArgs {
    #[arg(help = "Stands for the machine from now on: lowercase letters, digits, `-` and `_`")]
    #[arg(value_name = "NAME", value_parser = parse_node)]
    pub name: String,

    #[arg(help = "What `ssh` is given: user@host, or a Host of ~/.ssh/config")]
    #[arg(value_name = "SSH_DESTINATION")]
    pub ssh: String,

    #[arg(
        help = "Give the machine this tag, can be repeated. Its system and its architecture are tags by themselves"
    )]
    #[arg(long = "tag", value_name = "TAG", value_parser = parse_tag)]
    pub tags: Vec<String>,

    #[arg(
        help = "The directory there that relative paths count from. Put one with ~ into quotes [default: the home directory]"
    )]
    #[arg(long, value_name = "DIR")]
    pub workdir: Option<String>,

    #[arg(
        help = "Set this variable for every command there, can be repeated. The value is kept in ~/.config/arc/nodes.toml as it is"
    )]
    #[arg(long = "env", value_name = "KEY=VALUE", value_parser = parse_variable)]
    pub env: Vec<(String, String)>,

    #[arg(help = "Install this program there, instead of the one from the release")]
    #[arg(long, value_name = "PATH")]
    pub runner_binary: Option<PathBuf>,

    #[arg(help = "Replace the node that has this name")]
    #[arg(long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct NodeRmArgs {
    #[arg(help = "The node")]
    #[arg(value_name = "NAME", value_parser = parse_node)]
    pub name: String,

    #[arg(help = "Even if jobs still run there, or if nobody can tell")]
    #[arg(long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct NodeRefreshArgs {
    #[arg(help = "The node")]
    #[arg(value_name = "NAME", value_parser = parse_node)]
    pub name: String,

    #[arg(help = "Install this program there, instead of the one from the release")]
    #[arg(long, value_name = "PATH")]
    pub runner_binary: Option<PathBuf>,
}

#[derive(clap::Args)]
pub struct UpgradeArgs {
    #[arg(
        help = "Renew the tools that are installed on these nodes for their own use [default: those of this machine]"
    )]
    #[arg(value_name = "NODE", value_parser = parse_node)]
    pub nodes: Vec<String>,

    #[arg(help = "Go back to the version before this one, without a download")]
    #[arg(long, conflicts_with_all = ["to", "from"])]
    pub back: bool,

    #[arg(help = "Install this version [default: the newest]")]
    #[arg(long, value_name = "VERSION")]
    pub to: Option<String>,

    #[arg(
        help = "Take the packages from this directory or address, which has to look like the releases on GitHub"
    )]
    #[arg(long, value_name = "PLACE")]
    pub from: Option<String>,
}

fn parse_node(name: &str) -> Result<String, String> {
    check_name(name).map(|()| name.to_owned())
}

fn parse_tag(tag: &str) -> Result<String, String> {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    match !tag.is_empty() && tag.chars().all(is_allowed) {
        true => Ok(tag.to_owned()),
        false => Err("a tag has letters, digits, '-', '_' and '.'".to_owned()),
    }
}

fn parse_variable(given: &str) -> Result<(String, String), String> {
    let pair = given.split_once('=');
    let pair = pair.filter(|(name, _)| ash::cmdline::is_variable(name));
    let (name, value) = pair.ok_or("expected KEY=VALUE")?;
    Ok((name.to_owned(), value.to_owned()))
}

impl Cli {
    pub fn definition() -> Command {
        let mut command = Self::command();
        command.build();
        command
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given {
    pub start: usize,
    pub has_dashes: bool,
}

pub fn given_command(cli: &Command, args: &[OsString]) -> Option<Given> {
    let verb = command_index(args)?;
    let mut names = match args[verb].to_str()? {
        "run" => 0,
        "start" => 1,
        _ => return None,
    };
    let command = cli.find_subcommand(&args[verb])?;
    let known: Vec<&Arg> = command.get_arguments().collect();
    let mut index = verb + 1;
    while let Some(arg) = args.get(index) {
        if arg == "--" {
            return Some(Given {
                start: index + 1,
                has_dashes: true,
            });
        }
        if is_option(arg) {
            index += option(&known, arg)?.1;
        } else if names > 0 {
            names -= 1;
            index += 1;
        } else {
            return Some(Given {
                start: index,
                has_dashes: false,
            });
        }
    }
    None
}

fn is_option(arg: &OsStr) -> bool {
    let bytes = arg.as_encoded_bytes();
    bytes.len() > 1 && bytes[0] == b'-'
}

pub fn option<'a>(known: &[&'a Arg], arg: &OsStr) -> Option<(&'a Arg, usize)> {
    let text = arg.to_string_lossy();
    let (option, has_value) = match text.strip_prefix("--") {
        Some(long) => {
            let name = long.split('=').next();
            let option = known.iter().find(|arg| arg.get_long() == name)?;
            (option, long.contains('='))
        }
        None => {
            let mut signs = text.strip_prefix('-')?.chars();
            let short = signs.next();
            let option = known.iter().find(|arg| arg.get_short() == short)?;
            (option, signs.next().is_some())
        }
    };
    let takes_value = option.get_action().takes_values() && !has_value;
    Some((option, 1 + usize::from(takes_value)))
}

pub fn without_nodes(cli: &Command, args: &[OsString], given: Option<Given>) -> Vec<String> {
    const LEFT_OUT: [&str; 4] = ["node", "tag", "all", "skip-offline"];

    let verb = command_index(args).unwrap_or(args.len());
    let known = args.get(verb).and_then(|verb| cli.find_subcommand(verb));
    let known: Vec<&Arg> = known.map_or(Vec::new(), |it| it.get_arguments().collect());
    let end = given.map_or(args.len(), |given| {
        given.start - usize::from(given.has_dashes)
    });
    let mut words: Vec<&OsString> = args[1.min(verb)..verb].iter().collect();
    let mut index = verb + 1;
    while index < end {
        let (is_left_out, count) = match option(&known, &args[index]) {
            Some((option, count)) => {
                let name = option.get_long().unwrap_or_default();
                (LEFT_OUT.contains(&name), count)
            }
            None => (false, 1),
        };
        let next = (index + count).min(end);
        if !is_left_out {
            words.extend(&args[index..next]);
        }
        index = next;
    }
    words.extend(args.get(end..).unwrap_or_default());
    words
        .into_iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect()
}

pub fn command_index(args: &[OsString]) -> Option<usize> {
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        let text = arg.to_string_lossy();
        if !text.starts_with('-') {
            return Some(index);
        }
        let takes_value = matches!(&*text, "--max-chars" | "--session");
        index += 1 + usize::from(takes_value);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_repeated_on_other_nodes() {
        let cli = Cli::definition();
        let rest = |line: &[&str]| {
            let args: Vec<OsString> = line.iter().map(OsString::from).collect();
            without_nodes(&cli, &args, given_command(&cli, &args)).join(" ")
        };
        let one = [
            "arc",
            "--session",
            "x",
            "run",
            "-n",
            "a",
            "-nb",
            "--node=c",
            "-j2",
        ];
        assert_eq!(
            rest(&[&one[..], &["-C", "api", "--", "ls", "-n", "a", "--all"]].concat()),
            "--session x -j2 -C api -- ls -n a --all"
        );
        assert_eq!(
            rest(&[
                "arc",
                "run",
                "--tag",
                "gpu",
                "--skip-offline",
                "--json",
                "a && b"
            ]),
            "--json a && b"
        );
        assert_eq!(rest(&["arc", "run", "--all", "--shell", "x"]), "--shell x");
        assert_eq!(
            rest(&["arc", "run", "--script", "-", "-n", "a", "--", "x"]),
            "--script - -- x"
        );
    }
}
