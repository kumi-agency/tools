use std::io::{self, Write};
use std::thread;

use arc::client::Outcome;
use arc::config::Node;
use arc::model::{Envelope, Error, ErrorCode, exit, printable};
use arc::names::JobName;
use arc::request::{Answer, Job};
use ash::embed::Status;
use ash::text::command_line;
use serde_json::{Value, json};

use super::jobs::raw;
use super::several::look_again;
use super::unpushed::Unpushed;
use super::{Context, Response, at};

pub const DEFAULT_MAX_TOTAL: usize = 24_000;
pub const DEFAULT_MAX_CHARS: usize = 8000;
const MAX_COMMAND: usize = 400;

pub struct One {
    pub node: String,
    pub peer: Node,
    pub label: String,
    pub job: Option<Job>,
    pub came: Came,
    pub notes: Vec<String>,
}

pub enum Came {
    Answer(Answer),
    Cancelled(Answer, String),
    Lost,
    NotStarted(String),
    Refused(Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Failed,
    Unreachable,
    Open,
    NotStarted,
    Cancelled,
    Ok,
}

const STANDINGS: [Standing; 6] = [
    Standing::Failed,
    Standing::Unreachable,
    Standing::Open,
    Standing::NotStarted,
    Standing::Cancelled,
    Standing::Ok,
];

impl Came {
    pub fn of(outcome: Result<Outcome, Error>, reason: impl FnOnce() -> String) -> Self {
        match outcome {
            Ok(Outcome::Answer(answer)) => Self::Answer(answer),
            Ok(Outcome::Lost) => Self::Lost,
            Ok(Outcome::NotStarted) => Self::NotStarted(reason()),
            Err(error) => Self::Refused(error),
        }
    }

    pub fn cancelled(self, reason: String) -> Self {
        match self {
            Self::Answer(answer) => Self::Cancelled(answer, reason),
            other => other,
        }
    }

    pub fn is_stopped(&self) -> bool {
        matches!(self, Self::Answer(answer) if answer.status == Some(Status::Stopped))
    }

    pub fn standing(&self) -> Standing {
        match self {
            Self::Answer(answer) if answer.is_open() => Standing::Open,
            Self::Answer(answer) if answer.exit == 0 => Standing::Ok,
            Self::Answer(_) => Standing::Failed,
            Self::Cancelled(..) => Standing::Cancelled,
            Self::Lost => Standing::Open,
            Self::NotStarted(_) => Standing::NotStarted,
            Self::Refused(error) if error.code == ErrorCode::Unreachable => Standing::Unreachable,
            Self::Refused(_) => Standing::Failed,
        }
    }

    pub fn has_run(&self) -> bool {
        matches!(self, Self::Answer(_) | Self::Cancelled(..) | Self::Lost)
    }

    fn answer(&self) -> Option<&Answer> {
        match self {
            Self::Answer(answer) | Self::Cancelled(answer, _) => Some(answer),
            _ => None,
        }
    }

    fn replace(&mut self, new: Answer) {
        if let Self::Answer(answer) | Self::Cancelled(answer, _) = self {
            *answer = new;
        }
    }
}

impl One {
    fn standing(&self) -> Standing {
        self.came.standing()
    }

    fn name(&self) -> Option<String> {
        let (node, job) = (self.node.clone(), self.job.clone()?);
        Some(JobName { node, job }.shown())
    }
}

fn exit_code(all: &[One], skips_offline: bool) -> i32 {
    let has = |standing| all.iter().any(|one| one.standing() == standing);
    let failed = all.iter().find(|one| one.standing() == Standing::Failed);
    if let Some(failed) = failed {
        return failed.came.answer().map_or(exit::FAILURE, |it| it.exit);
    }
    let is_all_offline = all
        .iter()
        .all(|one| one.standing() == Standing::Unreachable);
    let counts_offline = !skips_offline || is_all_offline;
    if has(Standing::Unreachable) && counts_offline
        || has(Standing::NotStarted)
        || has(Standing::Cancelled)
    {
        return exit::FAILURE;
    }
    match has(Standing::Open) {
        true => exit::RUNNING,
        false => 0,
    }
}

pub struct Report<'a> {
    pub context: &'a Context,
    pub command: &'static str,
    pub noun: &'static str,
    pub is_raw: bool,
    pub max_total: usize,
    pub skips_offline: bool,
    pub shows_command: bool,
    pub needs_input: bool,
    pub unpushed: Vec<Unpushed>,
    pub again: &'a (dyn Fn(&[&str]) -> Vec<String> + Sync),
}

impl Report<'_> {
    pub fn print(&self, mut all: Vec<One>) -> Result<Response, Error> {
        for one in &all {
            for note in one.came.answer().iter().flat_map(|it| &it.notes) {
                let note = printable(note);
                self.context.note(&match all.len() {
                    1 => note,
                    _ => format!("{}: {note}", one.node),
                });
            }
        }
        if let [one] = &mut all[..]
            && let Came::Refused(error) = &one.came
        {
            let is_offline = error.code == ErrorCode::Unreachable;
            if !(is_offline && self.context.is_json) {
                return Err(at(&one.node)(error.clone()));
            }
        }
        if self.context.is_json {
            return Ok(self.json(all));
        }
        for unpushed in &self.unpushed {
            self.context.note(&unpushed.text());
        }
        match (self.is_raw, &all[..]) {
            (true, [one]) => self.raw_one(one),
            (true, _) => Ok(self.raw_all(&all)),
            (false, _) => Ok(self.text(all)),
        }
    }

    fn group(&self, one: &One) -> String {
        let node = &one.node;
        let mut text = match &one.came {
            Came::Answer(answer) => printable(&answer.text),
            Came::Cancelled(answer, reason) => {
                printable(&answer.text) + &format!("[arc] ended by --fail-fast, {reason}\n")
            }
            Came::Lost => self.lost(one),
            Came::NotStarted(reason) => format!("[{node}] not started, {reason}\n"),
            Came::Refused(error) => {
                let what = match (error.code, self.command) {
                    (ErrorCode::Unreachable, _) => "unreachable: ",
                    (_, "run" | "start") => "nothing was run: ",
                    _ => "",
                };
                let message = printable(&error.message).replace('\n', "\n  ");
                format!("[{node}] {what}{message}\n")
            }
        };
        if one
            .came
            .answer()
            .is_some_and(|it| it.exit == exit::NOT_FOUND)
        {
            text += &format!(
                "[arc] If PATH on {node} has changed: `{}`\n",
                self.context.command(&format!("node refresh {node}"))
            );
        }
        for note in &one.notes {
            text += &format!("[arc] {}\n", printable(note));
        }
        text
    }

    fn lost(&self, one: &One) -> String {
        let node = &one.node;
        let text = match &one.job {
            Some(Job::Number(run)) => format!("[{node}] #{run} connection lost, the job goes on\n"),
            Some(Job::Name(name)) => {
                format!("[{node}] {name}: connection lost, the job goes on\n")
            }
            _ => format!(
                "[{node}] connection lost before the start was confirmed; the command may not \
                 have started\n"
            ),
        };
        let name = one.name().unwrap_or_default();
        let wait = self.context.command(&format!("wait {name}"));
        text + &format!("[arc] Wait: `{wait}`\n")
    }

    fn text(&self, mut all: Vec<One>) -> Response {
        if let [one] = &all[..] {
            let exit = exit_code(&all, self.skips_offline);
            return Response {
                exit,
                ..Response::said(self.group(one))
            };
        }
        let mut texts: Vec<String> = all.iter().map(|one| self.group(one)).collect();
        let room = self.max_total.saturating_sub(chars(&self.summary(&all)));
        let wanted: Vec<usize> = texts.iter().map(|text| chars(text) + 1).collect();
        let mut shares = wanted.clone();
        if wanted.iter().sum::<usize>() > room {
            let least = all.iter().zip(&texts).map(|(one, text)| {
                let least = one.came.answer().map(|_| self.least(one, text));
                least.map_or(chars(text), |least| chars(&least)) + 1
            });
            let least: Vec<usize> = least.collect();
            let is_too_much = least.iter().sum::<usize>() > room;
            let reserved = if is_too_much { 40 } else { 0 };
            let left = room.saturating_sub(reserved);
            shares = share(&standings(&all), &wanted, &least, left);
            let cut: Vec<usize> = (0..all.len())
                .filter(|index| (1..wanted[*index]).contains(&shares[*index]))
                .collect();
            self.shorten(&mut all, &cut, &shares);
            for index in cut {
                let text = self.group(&all[index]);
                texts[index] = match chars(&text) < shares[index] {
                    true => text,
                    false => self.least(&all[index], &text),
                };
            }
        }
        let mut out = String::new();
        for (text, share) in texts.iter().zip(&shares) {
            if *share > 0 {
                out += text;
                out.push('\n');
            }
        }
        let missing = shares.iter().filter(|share| **share == 0).count();
        if missing > 0 {
            out += &format!("[arc] {} not shown\n\n", self.count(missing));
        }
        let exit = exit_code(&all, self.skips_offline);
        Response {
            exit,
            ..Response::said(out + &self.summary(&all))
        }
    }

    fn least(&self, one: &One, text: &str) -> String {
        let head = text.lines().next().unwrap_or_default();
        let head = ard::budget::elide_middle(head, 200);
        let log = one.name().unwrap_or_default();
        let log = self.context.command(&format!("log {log}"));
        format!("{head}\n[arc] Full log: `{log}`\n")
    }

    fn shorten(&self, all: &mut [One], which: &[usize], shares: &[usize]) {
        let own = |one: &One| {
            let whole = chars(&self.group(one));
            whole - one.came.answer().map_or(0, |it| chars(&it.text)).min(whole)
        };
        thread::scope(|scope| {
            for (index, one) in all.iter_mut().enumerate() {
                if !which.contains(&index) || one.came.answer().is_none() {
                    continue;
                }
                let max = match self.context.is_json {
                    true => shares[index],
                    false => shares[index].saturating_sub(own(one) + 1),
                };
                scope.spawn(move || {
                    let answer = look_again(self.context, one, Some(max), self.shows_command);
                    if let Ok(answer) = answer {
                        one.came.replace(answer);
                    }
                });
            }
        });
    }

    fn count(&self, count: usize) -> String {
        let end = if count == 1 { "" } else { "s" };
        format!("{count} {}{end}", self.noun)
    }

    fn summary(&self, all: &[One]) -> String {
        let of = |standing, is_lost| -> Vec<&str> {
            let is_it = |one: &&One| {
                one.standing() == standing && matches!(one.came, Came::Lost) == is_lost
            };
            all.iter().filter(is_it).map(|one| &*one.label).collect()
        };
        let mut parts = vec![format!("{} ok", of(Standing::Ok, false).len())];
        for (names, what) in [
            (of(Standing::Failed, false), "failed"),
            (of(Standing::Unreachable, false), "unreachable"),
            (of(Standing::Open, true), "with a lost connection"),
            (of(Standing::Open, false), "still running"),
            (of(Standing::Cancelled, false), "ended by --fail-fast"),
            (of(Standing::NotStarted, false), "not started"),
        ] {
            if !names.is_empty() {
                parts.push(format!("{} {what} ({})", names.len(), names.join(", ")));
            }
        }
        let mut text = format!("[arc] {}: {}\n", self.count(all.len()), parts.join(", "));
        let waits = self.waits(all);
        for words in &waits {
            text += &format!("      Wait:  `{}`\n", words.join(" "));
        }
        let again = self.retry(all).map(|again| command_line(&again));
        if let Some(again) = again.filter(|again| !again.is_empty()) {
            let again = match chars(&again) > MAX_COMMAND {
                true => ard::budget::elide_middle(&again, MAX_COMMAND).into_owned(),
                false => again,
            };
            let input = match self.needs_input {
                true => ", with the same input",
                false => "",
            };
            text += &format!("      Retry: `{again}`{input}\n");
        }
        text
    }

    fn waits(&self, all: &[One]) -> Vec<Vec<String>> {
        let open = all.iter().filter(|one| one.standing() == Standing::Open);
        let (alone, known): (Vec<&One>, Vec<&One>) =
            open.partition(|one| matches!(one.job, Some(Job::Request(_))));
        let names = |ones: &[&One]| -> Vec<String> {
            let names = ones.iter().filter_map(|one| one.name());
            names
                .flat_map(|name| name.split(' ').map(str::to_owned).collect::<Vec<_>>())
                .collect()
        };
        let mut calls: Vec<Vec<String>> = alone.iter().map(|one| names(&[*one])).collect();
        if !known.is_empty() {
            calls.insert(0, names(&known));
        }
        let wait = |names: Vec<String>| {
            let words = self.context.words().into_iter();
            words.chain(["wait".to_owned()]).chain(names).collect()
        };
        calls.into_iter().map(wait).collect()
    }

    fn retry(&self, all: &[One]) -> Option<Vec<String>> {
        let is_it =
            |one: &&One| matches!(one.standing(), Standing::Unreachable | Standing::NotStarted);
        let labels: Vec<&str> = all.iter().filter(is_it).map(|one| &*one.label).collect();
        (!labels.is_empty()).then(|| (self.again)(&labels))
    }

    fn raw_one(&self, one: &One) -> Result<Response, Error> {
        let exit = exit_code(std::slice::from_ref(one), self.skips_offline);
        let text = match (&one.came, &one.job) {
            (Came::Answer(answer), Some(job)) if !answer.is_open() => {
                let (node, job) = (one.node.clone(), job.clone());
                raw(self.context, &JobName { node, job }, None)?;
                String::new()
            }
            _ => self.group(one),
        };
        Ok(Response {
            exit,
            ..Response::said(text)
        })
    }

    fn raw_all(&self, all: &[One]) -> Response {
        let say = |text: &str| {
            let _ = io::stdout().write_all(text.as_bytes());
        };
        let mut exit = exit_code(all, self.skips_offline);
        for one in all {
            let job = one.job.clone().filter(|_| {
                let answer = one.came.answer();
                answer.is_some_and(|answer| !answer.is_open())
            });
            let Some(job) = job else {
                say(&(self.group(one) + "\n"));
                continue;
            };
            let text = self.group(one);
            say(text.lines().next().unwrap_or_default());
            say("\n");
            let node = one.node.clone();
            let name = JobName { node, job };
            match raw(self.context, &name, None) {
                Ok(b'\n') => say("\n"),
                Ok(_) => say("\n\n"),
                Err(error) => {
                    let log = self.context.command(&format!("log {} --raw", name.shown()));
                    let message = printable(&error.message);
                    say(&format!(
                        "\n[arc] the output is not whole: {message}\n      Log: `{log}`\n\n"
                    ));
                    exit = if exit == 0 { exit::FAILURE } else { exit };
                }
            }
        }
        Response {
            exit,
            ..Response::said(self.summary(all))
        }
    }

    fn json(&self, mut all: Vec<One>) -> Response {
        let output = |one: &One| {
            let answer = one.came.answer();
            let output = answer.and_then(|answer| answer.data["output"].as_str());
            output.map_or(0, chars)
        };
        let wanted: Vec<usize> = all.iter().map(output).collect();
        if all.len() > 1 && wanted.iter().sum::<usize>() > self.max_total {
            let least = vec![0; all.len()];
            let shares = share(&standings(&all), &wanted, &least, self.max_total);
            let is_cut = |index: &usize| shares[*index] < wanted[*index];
            let cut: Vec<usize> = (0..all.len()).filter(is_cut).collect();
            self.shorten(&mut all, &cut, &shares);
            for index in cut {
                let most = shares[index];
                if output(&all[index]) > most
                    && let Came::Answer(answer) | Came::Cancelled(answer, _) = &mut all[index].came
                {
                    let whole = answer.data["output"].as_str().unwrap_or_default();
                    let short = ard::budget::elide_middle(whole, most).into_owned();
                    answer.data["output"] = json!(short);
                    answer.data["truncated"] = json!(true);
                    answer.is_truncated = true;
                }
            }
        }
        let exit = exit_code(&all, self.skips_offline);
        let answers = || all.iter().filter_map(|one| one.came.answer());
        let is_truncated = answers().any(|answer| answer.is_truncated);
        let mut nexts: Vec<&Vec<String>> = answers().filter_map(|it| it.next.as_ref()).collect();
        let mut waits = self.waits(&all);
        let next = match (waits.len(), nexts.len()) {
            (1, _) => waits.pop(),
            (0, 1) => nexts.pop().cloned(),
            _ => None,
        };
        let mut data = json!({
            "exit_code": exit,
            "results": all.iter().map(result).collect::<Vec<_>>(),
        });
        if let Some(retry) = self.retry(&all) {
            data["retry"] = json!(retry);
            if self.needs_input {
                data["retry_needs_input"] = json!(true);
            }
        }
        if !self.unpushed.is_empty() {
            let all = self.unpushed.iter().map(Unpushed::json);
            data["not_pushed"] = all.collect();
        }
        let mut envelope = Envelope::new(self.command, exit == 0, data);
        envelope.truncated = is_truncated;
        envelope.next = next;
        if let [one] = &all[..]
            && let Came::Refused(error) = &one.came
        {
            envelope.error = Some(at(&one.node)(error.clone()));
        }
        Response::json(&envelope, exit)
    }
}

fn result(one: &One) -> Value {
    let (run, request) = match (&one.came, &one.job) {
        (Came::Refused(_) | Came::NotStarted(_), _) => (None, None),
        (_, Some(Job::Number(run))) => (Some(*run), None),
        (_, Some(Job::Request(request))) => (None, Some(request)),
        _ => (None, None),
    };
    let without = |status: &str, notes: &[&str]| {
        let mut data = json!({
            "node": one.node,
            "run": run,
            "request": request,
            "status": status,
            "exit_code": null,
        });
        if !notes.is_empty() {
            data["notes"] = json!(notes);
        }
        data
    };
    let mut data = match &one.came {
        Came::Answer(answer) => answer.data.clone(),
        Came::Cancelled(answer, _) => {
            let mut data = answer.data.clone();
            data["status"] = json!("cancelled");
            data
        }
        Came::Lost => without("connection_lost", &[]),
        Came::NotStarted(reason) => without("not_started", &[reason]),
        Came::Refused(error) => {
            let status = match error.code {
                ErrorCode::Unreachable => "unreachable",
                _ => "error",
            };
            let mut data = without(status, &[&error.message]);
            data["error"] = json!(error);
            data
        }
    };
    if !one.notes.is_empty() {
        let mut notes = data["notes"].as_array().cloned().unwrap_or_default();
        notes.extend(one.notes.iter().map(|note| json!(note)));
        data["notes"] = json!(notes);
    }
    data
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn standings(all: &[One]) -> Vec<Standing> {
    all.iter().map(One::standing).collect()
}

fn share(standings: &[Standing], wanted: &[usize], least: &[usize], room: usize) -> Vec<usize> {
    let mut left = room;
    let mut shares = vec![0; wanted.len()];
    let group = |standing| {
        let all = standings.iter().enumerate();
        let group = all.filter(move |(_, other)| **other == standing);
        group.map(|(index, _)| index)
    };
    let mut has_place = vec![false; wanted.len()];
    for index in STANDINGS.into_iter().flat_map(group) {
        let least = least[index].min(wanted[index]);
        if let Some(rest) = left.checked_sub(least) {
            (left, shares[index], has_place[index]) = (rest, least, true);
        }
    }
    for standing in STANDINGS {
        let mut open: Vec<usize> = group(standing).filter(|index| has_place[*index]).collect();
        open.sort_by_key(|index| wanted[*index] - shares[*index]);
        let mut count = open.len();
        for index in open {
            let more = (wanted[index] - shares[index]).min(left / count);
            shares[index] += more;
            left -= more;
            count -= 1;
        }
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(came: Came) -> One {
        let peer = "ssh = \"x\"\nplatform = \"x86_64-unknown-linux-musl\"\n";
        One {
            node: "n".to_owned(),
            peer: toml::from_str(peer).unwrap(),
            label: "n".to_owned(),
            job: Some(Job::Number(1)),
            came,
            notes: Vec::new(),
        }
    }

    fn ended(exit: i32, status: Status) -> Came {
        Came::Answer(Answer {
            exit,
            status: Some(status),
            ..Answer::default()
        })
    }

    fn refused(code: ErrorCode) -> Came {
        Came::Refused(Error::new(code, "x"))
    }

    #[test]
    fn a_node_without_a_result_is_never_a_success() {
        let ok = || ended(0, Status::Exited);
        let running = || ended(exit::RUNNING, Status::Running);
        let offline = || refused(ErrorCode::Unreachable);
        let code = |came: Vec<Came>, skips| {
            let all: Vec<One> = came.into_iter().map(one).collect();
            exit_code(&all, skips)
        };
        assert_eq!(code(vec![ok(), ok()], false), 0);
        let failed = || ended(7, Status::Exited);
        let all = vec![running(), offline(), failed(), ended(8, Status::Exited)];
        assert_eq!(code(all, false), 7);
        assert_eq!(code(vec![running(), offline(), ok()], false), 125);
        assert_eq!(code(vec![ok(), running()], false), 75);
        assert_eq!(code(vec![ok(), Came::Lost], false), 75);
        let own = ended(75, Status::Exited);
        assert_eq!(own.standing(), Standing::Failed);
        assert_eq!(code(vec![offline(), own], false), 75);

        assert_eq!(code(vec![ok(), offline()], true), 0);
        assert_eq!(code(vec![running(), offline()], true), 75);
        assert_eq!(code(vec![offline(), offline()], true), 125);
        assert_eq!(code(vec![ok(), refused(ErrorCode::Login)], true), 125);
        let waiting = Came::NotStarted("x".to_owned());
        assert_eq!(code(vec![running(), waiting], true), 125);
        let stopped = ended(143, Status::Stopped);
        assert!(stopped.is_stopped());
        let cancelled = stopped.cancelled("x".to_owned());
        assert_eq!(code(vec![cancelled, failed()], false), 7);
    }

    #[test]
    fn failures_get_their_room_first() {
        use Standing::{Failed, Ok, Open};

        let all = [Ok, Failed, Ok, Failed];
        let shares = share(&all, &[500, 100, 50, 900], &[10; 4], 1000);
        assert_eq!(shares, [10, 100, 10, 880]);
        let shares = share(&all, &[500, 100, 50, 300], &[10; 4], 1000);
        assert_eq!(shares, [500, 100, 50, 300]);
        let shares = share(&[Open, Ok, Ok], &[90, 90, 90], &[10; 3], 100);
        assert_eq!(shares, [80, 10, 10]);
        assert_eq!(share(&all, &[50; 4], &[10; 4], 25), [0, 12, 0, 13]);
    }
}
