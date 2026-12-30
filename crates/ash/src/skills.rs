use ard::{guide, similar};
use ash::model::Error;
use clap::{Arg, Command};
use serde::Serialize;

use crate::Cli;

const SKILLS: [(&str, &str); 17] = [
    ("ash", include_str!("skills/ash.md")),
    ("run", include_str!("skills/run.md")),
    ("again", include_str!("skills/again.md")),
    ("eval", include_str!("skills/eval.md")),
    ("log", include_str!("skills/log.md")),
    ("start", include_str!("skills/start.md")),
    ("restart", include_str!("skills/restart.md")),
    ("wait", include_str!("skills/wait.md")),
    ("stop", include_str!("skills/stop.md")),
    ("use", include_str!("skills/use.md")),
    ("status", include_str!("skills/status.md")),
    ("bind", include_str!("skills/bind.md")),
    ("unbind", include_str!("skills/unbind.md")),
    ("handover", include_str!("skills/handover.md")),
    ("end", include_str!("skills/end.md")),
    ("stats", include_str!("skills/stats.md")),
    ("rules", include_str!("skills/rules.md")),
];

const OPTIONS: &str = "{{options}}";

#[derive(Serialize)]
pub struct Skill {
    pub topic: &'static str,
    pub text: String,
}

pub fn of(command: Option<&str>) -> Skill {
    let known = SKILLS.iter().find(|(topic, _)| Some(*topic) == command);
    let (topic, text) = *known.unwrap_or(&SKILLS[0]);
    Skill {
        topic,
        text: with_all(text, topic),
    }
}

pub fn find(command: Option<&str>) -> Result<Skill, Error> {
    let topics = || SKILLS.iter().map(|(topic, _)| *topic);
    let Some(name) = command else {
        return Ok(of(None));
    };
    if name == guide::NAME {
        let guide = guide::guide("ash");
        return Ok(Skill {
            topic: guide.topic,
            text: guide.text,
        });
    }
    if topics()
        .chain(["skills", "help"])
        .any(|topic| topic == name)
    {
        return Ok(of(command));
    }
    let message = if let Some(topic) = similar::closest(name, topics()) {
        format!("no command is called '{name}'; did you mean 'ash skills {topic}'?")
    } else {
        let topics: Vec<&str> = topics().skip(1).collect();
        let topics = topics.join(", ");
        format!("no command is called '{name}'; there are skills for {topics}")
    };
    Err(Error::usage(message))
}

fn with_all(text: &str, topic: &str) -> String {
    let (mark, others) = guide::WITH_OTHERS;
    let text = text.replace(mark, others.trim_end());
    text.replace(OPTIONS, &options(topic))
}

fn options(topic: &str) -> String {
    let mut cli = Cli::definition();
    let command = cli.find_subcommand_mut(topic);
    let mut command = command.cloned().unwrap_or(cli);
    let usage = command.render_usage().to_string();
    let usage = usage.trim_start_matches("Usage: ").lines().map(str::trim);
    let usage: Vec<String> = usage.map(|form| format!("`{form}`")).collect();
    let mut lines = vec![format!("Usage: {}", usage.join(" or ")), String::new()];
    let is_global = |arg: &&Arg| arg.is_global_set();
    let (own, global): (Vec<&Arg>, Vec<&Arg>) = listed(&command).partition(|arg| !is_global(arg));
    lines.extend(own.into_iter().chain(global).map(line));
    lines.join("\n")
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
