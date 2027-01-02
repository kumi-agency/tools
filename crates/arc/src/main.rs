mod cli;
mod commands;
mod hints;
mod skills;

use std::ffi::OsString;
use std::process::ExitCode;

use arc::model::{Envelope, Error, exit};
#[cfg(unix)]
use arc::remote_env;
use arc::{forward, installed, runner, survival};
use clap::error::ErrorKind;
use clap::{Command, FromArgMatches};
use cli::{Cli, Subcommand};
use commands::{Context, Response};

fn main() -> ExitCode {
    ash::embed::init();
    let args: Vec<OsString> = std::env::args_os().collect();
    match hidden(&args) {
        Some(code) => code,
        None => call(args),
    }
}

fn call(mut args: Vec<OsString>) -> ExitCode {
    let mut definition = Cli::definition();
    let given = cli::given_command(&definition, &args);
    let own = &args[..given.map_or(args.len(), |given| given.start)];
    let is_json = own.iter().skip(1).any(|arg| arg == "--json");
    let as_given = args.clone();
    let rest_of_run = cli::without_nodes(&definition, &args, given);
    let has_dashes = given.is_some_and(|given| given.has_dashes);
    if let Some(given) = given.filter(|given| !given.has_dashes) {
        args.insert(given.start, "--".into());
    }
    let parsed = definition
        .try_get_matches_from_mut(&args)
        .and_then(|matches| Cli::from_arg_matches(&matches));
    match parsed {
        Ok(cli) => execute(cli, has_dashes, rest_of_run),
        Err(error) => explain(&error, &definition, &as_given, is_json).print(),
    }
}

fn hidden(args: &[OsString]) -> Option<ExitCode> {
    let argument = |index: usize| args.get(index).cloned();
    let result = match args.get(1)?.to_str()? {
        forward::COMMAND => return Some(forward::main(args.get(2).and_then(|it| it.to_str()))),
        #[cfg(unix)]
        remote_env::COMMAND => remote_env::main(argument(2)).map_err(|error| error.to_string()),
        survival::COMMAND => survival::main(argument(2)).map_err(|error| error.to_string()),
        installed::INSTALL => {
            let sum = argument(2).and_then(|sum| sum.into_string().ok());
            installed::install_self(sum.as_deref())
        }
        _ => return None,
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    })
}

fn execute(cli: Cli, has_dashes: bool, rest_of_run: Vec<String>) -> ExitCode {
    let context = Context {
        is_json: cli.json,
        max_chars: cli.max_chars,
        session: cli.session,
        current: std::env::current_dir().unwrap_or_default(),
        rest_of_run,
    };
    let name = cli.command.name();
    let result = match cli.command {
        Subcommand::Run(args) => commands::jobs::run(&context, args, has_dashes),
        Subcommand::Start(args) => commands::jobs::start(&context, args, has_dashes),
        Subcommand::Wait(args) => commands::jobs::wait(&context, args),
        Subcommand::Log(args) => commands::jobs::log(&context, args),
        Subcommand::Stop(args) => commands::jobs::stop(&context, args),
        Subcommand::Status(args) => commands::jobs::status(&context, args),
        Subcommand::Push(args) => commands::files::push(&context, args),
        Subcommand::Pull(args) => commands::files::pull(&context, args),
        Subcommand::Forward(args) => commands::forward::forward(&context, args),
        Subcommand::Node(command) => commands::node::node(&context, command),
        Subcommand::Upgrade(args) => commands::upgrade::upgrade(&context, args),
        Subcommand::Skills { command } => skill(command.as_deref(), cli.json),
        Subcommand::Runner { jobs, .. } => return runner::main(jobs),
    };
    let response = result.unwrap_or_else(|error| Response::refused(Some(name), error, cli.json));
    response.print()
}

fn explain(
    error: &clap::Error,
    definition: &Command,
    args: &[OsString],
    is_json: bool,
) -> Response {
    let command = cli::command_index(args).map(|index| args[index].to_string_lossy());
    match error.kind() {
        ErrorKind::DisplayHelp => Response::said(skills::of(command.as_deref()).text),
        ErrorKind::DisplayVersion => Response::said(error.to_string()),
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => Response {
            error: skills::of(command.as_deref()).text,
            exit: exit::FAILURE,
            ..Response::said(String::new())
        },
        ErrorKind::UnknownArgument
        | ErrorKind::InvalidSubcommand
        | ErrorKind::MissingRequiredArgument
            if hints::for_place(definition, args).is_some() =>
        {
            let message = hints::for_place(definition, args).unwrap_or_default();
            Response::refused(None, Error::usage(message), is_json)
        }
        _ => {
            let message = error.to_string();
            let message = message.trim().strip_prefix("error: ").unwrap_or(&message);
            let mut names = definition.get_subcommands().map(Command::get_name);
            let name = names.find(|name| Some(*name) == command.as_deref());
            let name = name.map(|name| &*name.to_owned().leak());
            Response::refused(name, Error::usage(message.trim()), is_json)
        }
    }
}

fn skill(command: Option<&str>, is_json: bool) -> Result<Response, Error> {
    let skill = skills::find(command)?;
    Ok(match is_json {
        true => Response::json(&Envelope::new("skills", true, &skill), 0),
        false => Response::said(skill.text),
    })
}
