use ard::{guide, similar};
use clap::{Arg, Command, CommandFactory};
use serde::Serialize;

use crate::cli::Cli;
use crate::failure::{Code, Failure};

const SKILLS: [(&str, &str); 16] = [
    ("aui", include_str!("skills/aui.md")),
    ("targets", include_str!("skills/targets.md")),
    ("use", include_str!("skills/use.md")),
    ("status", include_str!("skills/status.md")),
    ("view", include_str!("skills/view.md")),
    ("click", include_str!("skills/click.md")),
    ("type", include_str!("skills/type.md")),
    ("key", include_str!("skills/key.md")),
    ("scroll", include_str!("skills/scroll.md")),
    ("screen", include_str!("skills/screen.md")),
    ("handoff", include_str!("skills/handoff.md")),
    ("wait", include_str!("skills/wait.md")),
    ("pass", include_str!("skills/pass.md")),
    ("reject", include_str!("skills/reject.md")),
    ("cancel", include_str!("skills/cancel.md")),
    ("rules", include_str!("skills/rules.md")),
];

const OPTIONS: &str = "{{options}}";

#[derive(Serialize)]
pub struct Skill {
    pub topic: &'static str,
    pub text: String,
}

pub fn name_of(command: &str) -> Option<&'static str> {
    let mut topics = SKILLS.iter().map(|(topic, _)| *topic).skip(1);
    topics.find(|topic| *topic == command)
}

pub fn of(command: Option<&str>) -> Skill {
    let known = SKILLS.iter().find(|(topic, _)| Some(*topic) == command);
    let (topic, text) = *known.unwrap_or(&SKILLS[0]);
    Skill {
        topic,
        text: with_all(text, topic),
    }
}

pub fn find(command: Option<&str>) -> Result<Skill, Failure> {
    let topics = || SKILLS.iter().map(|(topic, _)| *topic);
    let Some(name) = command else {
        return Ok(of(None));
    };
    if topics()
        .chain(["skills", "help"])
        .any(|topic| topic == name)
    {
        return Ok(of(command));
    }
    let message = if let Some(topic) = similar::closest(name, topics()) {
        format!("no command is called '{name}'; did you mean 'aui skills {topic}'?")
    } else {
        let topics: Vec<&str> = topics().skip(1).collect();
        let topics = topics.join(", ");
        format!("no command is called '{name}'; there are skills for {topics}")
    };
    Err(Failure::new(Code::Usage, message))
}

fn with_all(text: &str, topic: &str) -> String {
    let (mark, others) = guide::WITH_OTHERS;
    let text = text.replace(mark, others.trim_end());
    text.replace(OPTIONS, &options(topic))
}

fn options(topic: &str) -> String {
    let mut cli = Cli::command();
    cli.build();
    let command = cli.find_subcommand_mut(topic);
    let mut command = command.cloned().unwrap_or(cli);
    let is_global = |arg: &&Arg| arg.is_global_set();
    let mut lines = vec![usage(&mut command), String::new()];
    let (own, global): (Vec<&Arg>, Vec<&Arg>) = listed(&command).partition(|arg| !is_global(arg));
    lines.extend(own.into_iter().chain(global).map(line));
    lines.join("\n")
}

fn usage(command: &mut Command) -> String {
    let usage = command.render_usage().to_string();
    let usage = usage.trim_start_matches("Usage: ").lines().map(str::trim);
    let usage: Vec<String> = usage.map(|form| format!("`{form}`")).collect();
    format!("Usage: {}", usage.join(" or "))
}

fn listed(command: &Command) -> impl Iterator<Item = &Arg> {
    let is_listed =
        |arg: &&Arg| !arg.is_hide_set() && arg.get_id() != "help" && arg.get_id() != "version";
    command.get_arguments().filter(is_listed)
}

fn line(arg: &Arg) -> String {
    let value = arg.get_value_names().map(|names| names.join(" "));
    let takes_value = arg.get_action().takes_values();
    let value = value.filter(|_| takes_value).unwrap_or_default();
    let short = arg.get_short_and_visible_aliases().unwrap_or_default();
    let long = arg.get_long_and_visible_aliases().unwrap_or_default();
    let short = short.into_iter().map(|name| format!("-{name}"));
    let long = long.into_iter().map(|name| format!("--{name}"));
    let mut names: Vec<String> = short.chain(long).collect();
    if names.is_empty() {
        names.push(value);
    } else if !value.is_empty() {
        for name in &mut names {
            *name = format!("{name} {value}");
        }
    }
    let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    let help = arg.get_long_help().or(arg.get_help());
    let help = help.map(ToString::to_string).unwrap_or_default();
    let help: Vec<&str> = help.split_whitespace().collect();
    format!("- {}: {}", names.join(", "), help.join(" "))
}
