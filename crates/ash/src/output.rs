use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::capture::{Part, STREAMS, open_log, stream_log};
use crate::chosen;
use crate::config::Config;
use crate::fold::{self, Body, Extent, Keep, Kind, plural};
use crate::model::exit;
use crate::protocol::{Job, Left, Masked, Outcome, Status};
use crate::secrets::{self, Secrets};
use crate::text::{ash, ash_words, listed};
use crate::unresolved::{self, Failing};
use crate::voice::{self, command, name};

const MAX_NOTE: usize = 600;
pub const RUNNING_LINES: usize = 20;
const SILENT_MS: u64 = 30_000;
const MAX_UNFINISHED: usize = 200;
const MAX_NAMED: usize = 20;

#[derive(Debug, Clone)]
pub struct Target {
    pub run: u64,
    pub label: String,
    pub slot: Option<String>,
    pub job: Option<String>,
    pub dir: String,
    pub log: PathBuf,
    pub outcome: Outcome,
    pub timeout_ms: Option<u64>,
    pub command: Option<String>,
    pub repeats: Option<u64>,
    pub without: Vec<String>,
    pub changes: Option<String>,
    pub also_failed: Vec<Failing>,
    pub is_chosen: bool,
    pub secrets: Secrets,
}

pub fn exit_code(targets: &[Target], signal: Option<i32>) -> i32 {
    match targets
        .iter()
        .find(|target| target.standing() == Standing::Failed)
    {
        Some(failed) => code(&failed.outcome, signal),
        None if targets.iter().any(Target::is_open) => exit::RUNNING,
        None if targets.iter().any(Target::is_cancelled) => exit::STOPPED,
        None => 0,
    }
}

fn code(outcome: &Outcome, signal: Option<i32>) -> i32 {
    match (outcome.status, outcome.code(), signal) {
        (Status::Interrupted, _, Some(signal)) => exit::SIGNAL_BASE + signal,
        (_, Some(code), _) => code,
        _ => exit::FAILURE,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Ok,
    Failed,
    Cancelled,
    Open,
}

impl Target {
    pub fn new(job: &Job, outcome: Outcome) -> Self {
        Self {
            is_chosen: chosen::is_all_theirs(&job.script),
            run: job.run,
            label: job.place.label.clone(),
            slot: job.place.slot.clone(),
            job: job.name.clone(),
            dir: job.place.dir.shown().into_owned(),
            log: job.log.clone().into(),
            outcome,
            timeout_ms: job.timeout_ms,
            command: None,
            repeats: None,
            without: Vec::new(),
            changes: None,
            also_failed: Vec::new(),
            secrets: Secrets::of(&job.place),
        }
    }

    pub fn is_open(&self) -> bool {
        self.outcome.status.is_open()
    }

    fn is_cancelled(&self) -> bool {
        self.outcome.status == Status::Cancelled
    }

    pub fn standing(&self) -> Standing {
        match self.outcome.is_ok() {
            _ if self.is_open() => Standing::Open,
            _ if self.is_cancelled() => Standing::Cancelled,
            true => Standing::Ok,
            false => Standing::Failed,
        }
    }

    pub fn header(&self) -> String {
        let Self {
            run, label, dir, ..
        } = self;
        let time = duration(self.outcome.duration_ms);
        let job = self.job.as_deref().unwrap_or_default();
        let end = match self.outcome.status {
            Status::Detached => format!("DETACHED -> job: {job} (running {time})"),
            Status::Queued if !job.is_empty() => format!("QUEUED -> job: {job}"),
            Status::Queued | Status::Lost => self.end(),
            Status::Running if !job.is_empty() => format!("running ({time}) job: {job}"),
            _ => format!("{} ({time})", self.end()),
        };
        format!("[{label}] #{run} {dir} {end}")
    }

    pub fn end(&self) -> String {
        let outcome = &self.outcome;
        match outcome.status {
            Status::Exited => {
                let code = outcome.exit_code.unwrap_or_default();
                let mismatch = outcome.mismatch.as_ref();
                let but = mismatch.map_or(String::new(), |found| format!(", but {}", found.text));
                format!("exit={code}{but}")
            }
            Status::Signaled => {
                format!("signal={}", outcome.signal.as_deref().unwrap_or("unknown"))
            }
            Status::Timeout => "timeout".to_owned(),
            Status::SpawnError => "spawn-error".to_owned(),
            Status::Interrupted => "interrupted".to_owned(),
            Status::Stopped => "stopped".to_owned(),
            Status::Cancelled => "cancelled".to_owned(),
            Status::OutputLimit => "output-limit".to_owned(),
            Status::Lost => "lost".to_owned(),
            Status::Running | Status::Detached => "running".to_owned(),
            Status::Queued => "queued".to_owned(),
        }
    }

    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        for Masked { command, exit_code } in &self.outcome.masked_failures {
            notes.push(format!(
                "`{command}` before a `;` has failed with exit code {exit_code}"
            ));
        }
        if self.outcome.status == Status::Timeout
            && let Some(limit) = self.timeout_ms
        {
            let limit = duration(limit);
            notes.push(match voice::is_own() {
                true => format!("ended after {limit}; --timeout sets another limit"),
                false => format!("ended after {limit}, its time limit"),
            });
        }
        if self.outcome.status == Status::OutputLimit {
            notes.push("ended because its log has reached the limit".to_owned());
        }
        notes.extend(self.outcome.notes.iter().cloned());
        notes.extend(self.secrets.problems());
        notes.extend(self.silence());
        let (detached, left): (Vec<_>, Vec<_>) =
            (self.outcome.left.iter()).partition(|left| left.detached.is_some());
        if !detached.is_empty() {
            let name = |left: &&Left| {
                let program = left.detached.as_ref().map(|detached| &*detached.name);
                format!("{} (pgid {})", program.unwrap_or_default(), left.group)
            };
            let names = detached.iter().map(name).collect::<Vec<_>>().join(", ");
            let stop = command("stop", self.run, "");
            let how = match voice::is_own() {
                true => format!("{} ends it, and to end it now: {stop}", ash("end")),
                false => format!("to end it: {stop}"),
            };
            notes.push(format!(
                "left running in the background, in a session of its own: {names}; {how}"
            ));
        }
        for left in left {
            let count = plural(left.members.len(), "process");
            let next = match voice::is_own() {
                true => format!("; next time, {} keeps the output too", ash("start NAME")),
                false => String::new(),
            };
            notes.push(format!(
                "left running in the background: {count} (group {}); to end: {}{next}",
                left.group,
                command("stop", self.run, ""),
            ));
        }
        notes.extend(unresolved::note(&self.also_failed));
        let cut = |note: String| {
            let note = self.secrets.hide(&note).replace('\n', " ");
            ard::budget::elide_middle(&note, MAX_NOTE).into_owned()
        };
        notes.into_iter().map(cut).collect()
    }

    pub fn notes_in_json(&self, body: &Body) -> Vec<String> {
        let notes = self.outcome.notes.iter().cloned();
        let mut notes: Vec<String> = notes.chain(self.secrets.problems()).collect();
        notes.extend(body.problem.as_deref().map(plain));
        if self.secrets.was_seen() && body.text.contains(secrets::HIDDEN) {
            notes.push(secrets::note().to_owned());
        }
        let hide = |note: String| self.secrets.hide(&note).into_owned();
        notes.into_iter().map(hide).collect()
    }

    pub fn kind(&self) -> Kind {
        match self.outcome.is_ok() {
            true => Kind::Success,
            false => Kind::Failure,
        }
    }

    pub fn head(&self) -> String {
        let mut head = self.header() + "\n";
        if let Some(command) = &self.command {
            let command = self.secrets.hide(command).replace('\n', " ");
            let command = ard::budget::elide_middle(&command, MAX_NOTE);
            head += &match self.repeats {
                Some(run) if !self.without.is_empty() => {
                    let without = listed(&self.without);
                    own_line(&format!("again #{run} without {without}: {command}"))
                }
                Some(run) => own_line(&format!("again #{run}: {command}")),
                None => own_line(&format!("Command: {command}")),
            };
        }
        head
    }

    pub fn render(&self, max: usize) -> io::Result<String> {
        self.explained(max, |max| match self.is_open() {
            true => self.render_open(max, true),
            false => Ok(self.render_ended(max)),
        })
    }

    fn explained(
        &self,
        max: usize,
        render: impl FnOnce(usize) -> io::Result<String>,
    ) -> io::Result<String> {
        let note = own_line(secrets::note());
        if self.secrets.is_empty() || max < 4 * note.len() {
            return render(max);
        }
        let text = render(max - note.len())?;
        Ok(
            match self.secrets.was_seen() && text.contains(secrets::HIDDEN) {
                true => text + &note,
                false => text,
            },
        )
    }

    pub fn raw_note(&self) -> String {
        match self.secrets.was_seen() {
            true => own_line(secrets::note()),
            false => String::new(),
        }
    }

    pub fn mismatch(&self) -> Option<String> {
        let mismatch = self.outcome.mismatch.as_ref();
        mismatch.map(|found| found.text.clone())
    }

    pub fn why_it_fails(&self) -> Option<String> {
        let is_hidden = self.outcome.code() != self.outcome.exit_code;
        is_hidden.then(|| match voice::is_own() {
            true => format!(
                "the exit code is 1 because of that; {} leaves it at 0",
                ash("run --allow-failures")
            ),
            false => "the exit code is 1 because of that".to_owned(),
        })
    }

    fn render_ended(&self, max: usize) -> String {
        let notes = self.why_it_fails().into_iter().chain(self.notes());
        let notes: String = notes.map(|note| own_line(&note)).collect();
        let text = self.render_log(max, &notes);
        if let Some(changes) = &self.changes {
            let log = own_line(&format!("full log: {}", command("log", self.run, "")));
            let report = self.head() + changes + &notes + &log;
            let chars = chars_of(&report);
            let is_longer = |log: io::Result<Option<Body>>| matches!(log, Ok(None));
            if chars < chars_of(&text)
                || chars <= max.min(fold::SHORT)
                    && is_longer(fold::whole(&self.log, &self.secrets, chars))
            {
                return report;
            }
        }
        text
    }

    fn render_log(&self, max: usize, notes: &str) -> String {
        let header = self.head();
        let used = header.chars().count() + notes.chars().count();
        let Some(left) = max.checked_sub(used) else {
            return self.smallest(max);
        };
        let mut body = self.body(left, |body| match body.is_truncated {
            true => chars_of(&self.hint(body)) + 1,
            false => 0,
        });
        let problem = body.problem.take();
        let problem = problem.map(|problem| own_line(&plain(&problem)));
        let hint = match body.is_truncated {
            true => self.hint(&body) + "\n",
            false => String::new(),
        };
        let text = header + &body.text + notes + &problem.unwrap_or_default() + &hint;
        if text.chars().count() > max {
            return self.smallest(max);
        }
        text
    }

    pub fn body(&self, max: usize, hint: impl Fn(&Body) -> usize) -> Body {
        let (log, secrets) = (&self.log, &self.secrets);
        let body = match self.is_chosen {
            true => fold::as_it_is(log, secrets, max, &hint),
            false => Ok(None),
        };
        let body = match body {
            Ok(None) => fold::fold(log, secrets, self.kind(), max, hint),
            Ok(Some(body)) => Ok(body),
            Err(error) => Err(error),
        };
        body.unwrap_or_else(|error| Body {
            problem: Some(format!("cannot read the log: {error}")),
            ..Body::default()
        })
    }

    fn render_open(&self, max: usize, has_hints: bool) -> io::Result<String> {
        let mut head = self.head();
        for note in self.notes() {
            head += &own_line(&note);
        }
        let (mut parts, extent) = self.extent()?;
        let hints = match has_hints {
            true => unfinished(&extent) + &self.open_hints(Some(&extent)),
            false if self.outcome.status == Status::Queued => String::new(),
            false => self.later(&extent),
        };
        let used = chars_of(&head) + chars_of(&hints);
        if used > max {
            return Ok(self.smallest(max));
        }
        let body = self.last_lines(&mut parts, max - used, &extent)?;
        Ok(head + &body.text + &hints)
    }

    pub fn later(&self, extent: &Extent) -> String {
        let next = command("log", self.run, &format!(":{}-", extent.last + 1));
        unfinished(extent) + &own_line(&format!("New lines later: {next}"))
    }

    pub fn extent(&self) -> io::Result<(Vec<Part>, Extent)> {
        let mut parts = open_log(&self.log)?;
        let mut extent = Extent::of(&mut parts, &self.secrets)?;
        if self.is_open() && extent.unfinished.is_none() {
            for stream in STREAMS {
                let stream = open_log(&stream_log(&self.log, stream))?;
                let mut stream: Vec<Part> = stream.into_iter().collect();
                let mut end = Extent::of(&mut stream, &self.secrets)?;
                extent.unfinished = extent.unfinished.or(end.unfinished.take());
            }
        }
        Ok((parts, extent))
    }

    pub fn silent_ms(&self) -> Option<u64> {
        let runs = matches!(self.outcome.status, Status::Running | Status::Detached);
        silent_ms(&self.log).filter(|_| runs)
    }

    pub fn silence(&self) -> Option<String> {
        let silent = self.silent_ms().filter(|time| *time >= SILENT_MS)?;
        Some(format!("no output for {}", duration(silent)))
    }

    pub fn open_hints(&self, extent: Option<&Extent>) -> String {
        let of_job = |verb: &str, rest: &str| match &self.job {
            Some(job) => ash(&format!("{verb} {job}{rest}")),
            None => command(verb, self.run, rest),
        };
        let what = match self.outcome.status {
            Status::Queued => "Command waits for its turn in the background.",
            _ => "Command still running in background.",
        };
        let mut logs = of_job("log", " --tail 30");
        if let Some(extent) = extent
            && self.outcome.status != Status::Queued
        {
            let next = command("log", self.run, &format!(":{}-", extent.last + 1));
            logs += &format!("`, new lines: `{next}");
        }
        let wait = of_job("wait", " --timeout 60s");
        let stop = of_job("stop", "");
        let what = own_line(what);
        format!("{what}      Logs: `{logs}`\n      Wait: `{wait}`\n      Stop: `{stop}`\n")
    }

    fn smallest(&self, max: usize) -> String {
        let header = self.header();
        let log = command("log", self.run, "");
        let hint = "\n".to_owned() + &own_line(&format!("Full log: {log}"));
        let room = max.saturating_sub(hint.len());
        if room >= 40 {
            ard::budget::elide_middle(&header, room).into_owned() + &hint
        } else {
            let header = ard::budget::elide_middle(&header, max.saturating_sub(1));
            header.into_owned() + "\n"
        }
    }

    fn hint(&self, body: &Body) -> String {
        if body.is_binary {
            return format!("[{}] Full log: {}", name(), self.log.display());
        }
        let log = |rest: &str| command("log", self.run, rest);
        let mut text = format!("[{}] ", name());
        text += &match (body.error_lines, self.kind()) {
            _ if self.is_chosen => String::new(),
            (0, Kind::Failure) => {
                "No error line recognised, which does not prove success. ".to_owned()
            }
            (0, Kind::Success) => String::new(),
            (errors, kind) => {
                let shown = match body.error_lines_shown {
                    shown if shown == errors => "all".to_owned(),
                    shown => shown.to_string(),
                };
                let odd = match kind {
                    Kind::Success => " although it has succeeded",
                    Kind::Failure => "",
                };
                let errors = plural(errors, "error line");
                format!("{errors} recognised{odd}, {shown} shown. ")
            }
        };
        if body.unlisted > 0 {
            let tests = plural(body.unlisted, "more failed test");
            let max = (chars_of(&body.text) + body.unlisted_chars) * 4 / 3 + 1000;
            let max = max.next_multiple_of(1000);
            text += &format!(
                "Not listed: {tests}, see {}. ",
                log(&format!(" --max-chars {max}"))
            );
        }
        if body.reasons_left_out > 0 {
            let reasons = plural(body.reasons_left_out, "reason");
            let max = (chars_of(&body.text) * 3 / 2 + body.reason_chars).max(body.reason_chars * 2);
            let max = (max + 1000).next_multiple_of(1000);
            text += &format!(
                "Cut or left out: {reasons} from result files, see {}. ",
                log(&format!(" --max-chars {max}"))
            );
        }
        if let Some(line) = body.cut_error {
            text += &format!("Line {line} was cut: {}. ", log(&format!(":{line}")));
        }
        let of = match (body.unshown, body.gap()) {
            (_, Some((start, end))) if self.is_chosen => format!(":{start}-{end}"),
            (Some((start, end)), _) if self.kind() == Kind::Failure => format!(":{start}-{end}"),
            (_, Some(_)) => String::new(),
            (_, None) => " --raw".to_owned(),
        };
        text += &format!("Full log: {}", log(&of));
        text
    }

    pub fn lines(
        &self,
        parts: &mut [Part],
        lines: (usize, usize),
        keep: Keep,
        max: usize,
    ) -> io::Result<Body> {
        let body = fold::part(parts, &self.secrets, lines, keep, max)?;
        Ok(match self.is_chosen {
            true => body.without_errors(),
            false => body,
        })
    }

    pub fn max_chars(&self, config: &Config) -> usize {
        match self.is_chosen {
            true => config.chosen_chars,
            false => config.max_chars,
        }
    }

    pub fn last_lines(&self, parts: &mut [Part], max: usize, extent: &Extent) -> io::Result<Body> {
        let total = extent.last;
        let start = (total.saturating_sub(RUNNING_LINES) + 1).max(extent.first);
        let mut body = self.lines(parts, (start, total), Keep::End, max)?;
        body.total_lines = total;
        match body.gaps.first_mut() {
            Some(gap) => gap.0 = 1,
            None if start > 1 => body.gaps.push((1, start - 1)),
            None => {}
        }
        body.is_truncated |= !body.gaps.is_empty();
        Ok(body)
    }
}

pub fn silent_ms(log: &Path) -> Option<u64> {
    let written = |log: &Path| log.metadata().and_then(|log| log.modified()).ok();
    let streams = STREAMS.map(|stream| written(&stream_log(log, stream)));
    let last = streams.into_iter().chain([written(log)]).flatten();
    let time = last.max()?.elapsed().ok()?;
    u64::try_from(time.as_millis()).ok()
}

pub fn own_line(text: &str) -> String {
    format!("[{}] {text}\n", name())
}

fn plain(problem: &str) -> String {
    let problem = ard::budget::elide_middle(problem, 200).replace('\n', " ");
    format!(
        "this is not folded as usual, because of an error in {}: {problem}",
        name()
    )
}

pub fn unfinished(extent: &Extent) -> String {
    let Some(text) = &extent.unfinished else {
        return String::new();
    };
    let line = extent.last + 1;
    let text = fold::cut(text, MAX_UNFINISHED);
    own_line(&format!("line {line} has no end yet: {text}"))
}

fn max_total_chars(targets: &[Target], config: &Config) -> usize {
    match targets.iter().any(|target| target.is_chosen) {
        true => config.chosen_total_chars,
        false => config.max_total_chars,
    }
}

fn chars_of(text: &str) -> usize {
    text.chars().count()
}

pub fn text(targets: &[Target], config: &Config) -> io::Result<String> {
    let max_total_chars = max_total_chars(targets, config);
    if let [target] = targets {
        return target.render(target.max_chars(config).min(max_total_chars));
    }
    let summary = summary(targets, max_total_chars);
    let room = max_total_chars.saturating_sub(summary.chars().count());
    let render = |target: &Target, max| match target.is_open() {
        true => target.explained(max, |max| target.render_open(max, false)),
        false => target.render(max),
    };
    let wanted: Vec<String> = targets
        .iter()
        .map(|target| render(target, target.max_chars(config)))
        .collect::<io::Result<_>>()?;
    let chars: Vec<usize> = wanted.iter().map(|text| chars_of(text)).collect();
    if chars.iter().sum::<usize>() + targets.len() <= room {
        let texts = wanted.into_iter().map(|text| text + "\n");
        return Ok(texts.collect::<String>() + &summary);
    }

    let least: Vec<usize> = targets
        .iter()
        .zip(&chars)
        .map(|(target, chars)| chars_of(&target.smallest(target.max_chars(config))).min(*chars))
        .collect();
    let groups = by_standing(targets);
    let unlisted = |count| own_line(&format!("{} not listed", plural(count, "target"))) + "\n";
    let is_too_much = least.iter().sum::<usize>() + targets.len() > room;
    let reserved = if is_too_much {
        unlisted(targets.len()).len()
    } else {
        0
    };
    let mut left = room.saturating_sub(reserved);
    let mut shares = vec![0; targets.len()];
    for index in groups.iter().flatten() {
        if let Some(rest) = left.checked_sub(least[*index] + 1) {
            (left, shares[*index]) = (rest, least[*index]);
        }
    }
    for group in &groups {
        let listed: Vec<usize> = group
            .iter()
            .copied()
            .filter(|index| shares[*index] > 0)
            .collect();
        share_out(&listed, &chars, &mut shares, &mut left);
    }

    let mut out = String::new();
    for (index, text) in wanted.into_iter().enumerate() {
        let share = shares[index];
        if share == 0 {
            continue;
        }
        out += &match chars_of(&text) <= share {
            true => text,
            false => render(&targets[index], share)?,
        };
        out.push('\n');
    }
    let count = shares.iter().filter(|share| **share == 0).count();
    if count > 0 && out.chars().count() + unlisted(count).len() <= room {
        out += &unlisted(count);
    }
    Ok(out + &summary)
}

fn by_standing(targets: &[Target]) -> [Vec<usize>; 4] {
    let order = [
        Standing::Failed,
        Standing::Open,
        Standing::Cancelled,
        Standing::Ok,
    ];
    order.map(|standing| {
        let indices = 0..targets.len();
        indices
            .filter(|index| targets[*index].standing() == standing)
            .collect()
    })
}

fn share_out(group: &[usize], wanted: &[usize], shares: &mut [usize], left: &mut usize) {
    let mut open: Vec<usize> = group.to_vec();
    open.sort_by_key(|index| wanted[*index] - shares[*index]);
    let mut count = open.len();
    for index in open {
        let more = (wanted[index] - shares[index]).min(*left / count);
        shares[index] += more;
        *left -= more;
        count -= 1;
    }
}

pub fn summary(targets: &[Target], max: usize) -> String {
    let of = |standing| -> Vec<&Target> {
        let targets = targets.iter();
        targets
            .filter(|target| target.standing() == standing)
            .collect()
    };
    let (failed, open) = (of(Standing::Failed), of(Standing::Open));
    let cancelled = of(Standing::Cancelled);
    let ok = targets.len() - failed.len() - open.len() - cancelled.len();
    let count = |targets: &[&Target], what: &str, has_names: bool| {
        if targets.is_empty() {
            return String::new();
        }
        let names = targets.iter().take(MAX_NAMED).map(|target| &*target.label);
        let names = names.collect::<Vec<_>>().join(", ");
        let names = match has_names {
            true => format!(" ({names}{})", more(targets)),
            false => String::new(),
        };
        format!(", {} {what}{names}", targets.len())
    };
    let first = |has_names| {
        let failed = count(&failed, "failed", has_names);
        let cancelled = count(&cancelled, "cancelled", has_names);
        let open = count(&open, "in background", has_names);
        let all = targets.len();
        own_line(&format!("{all} targets: {ok} ok{failed}{cancelled}{open}"))
    };
    let wait = match open.is_empty() {
        true => String::new(),
        false => format!("      Wait:   `{}`\n", wait_words(&open).join(" ")),
    };
    let logs = failed.iter().take(MAX_NAMED);
    let logs = logs.map(|target| format!("`{}`", command("log", target.run, "")));
    let logs = match failed.is_empty() {
        true => String::new(),
        false => {
            let logs = logs.collect::<Vec<_>>().join(", ");
            format!("      Failed: {logs}{}\n", more(&failed))
        }
    };
    let whole = first(true) + &logs + &wait;
    if chars_of(&whole) <= max / 2 {
        whole
    } else {
        first(false) + &wait
    }
}

fn more(targets: &[&Target]) -> String {
    match targets.len().saturating_sub(MAX_NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    }
}

fn wait_words(open: &[&Target]) -> Vec<String> {
    let runs = open.iter().map(|target| target.run.to_string());
    let words = ash_words().into_iter().chain(["wait".to_owned()]);
    words.chain(runs).collect()
}

pub fn list(name: &str, items: &[String], max: usize) -> String {
    let mut line = format!("{:<6} ", format!("{name}:"));
    let mut left = max.saturating_sub(chars_of(&line) + " | 9999 more\n".len());
    let mut count = 0;
    for item in items {
        let Some(rest) = left.checked_sub(chars_of(item) + 3) else {
            break;
        };
        left = rest;
        line += if count > 0 { " | " } else { "" };
        line += item;
        count += 1;
    }
    match items.len() - count {
        _ if count == 0 => String::new(),
        0 => line + "\n",
        more => line + &format!(" | {more} more\n"),
    }
}

pub fn duration(millis: u64) -> String {
    match millis {
        0..1000 => format!("{millis}ms"),
        1000..60_000 => format!("{}.{}s", millis / 1000, millis % 1000 / 100),
        60_000..3_600_000 => format!("{}m{:02}s", millis / 60_000, millis / 1000 % 60),
        _ => format!("{}h{:02}m", millis / 3_600_000, millis / 60_000 % 60),
    }
}

#[derive(Debug, Serialize)]
pub struct RunData {
    pub exit_code: i32,
    pub results: Vec<RunResult>,
}

#[derive(Debug, Serialize)]
pub struct RunResult {
    pub run: u64,
    pub job: Option<String>,
    pub slot: Option<String>,
    pub dir: String,
    pub status: Status,
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<String>,
    pub signal: Option<String>,
    pub duration_ms: u64,
    pub output: String,
    pub truncated: bool,
    pub omitted_lines: usize,
    pub error_lines: usize,
    pub error_lines_shown: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub failed_tests: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub failed_tests_unlisted: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub reasons_left_out: usize,
    pub log: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent_ms: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub masked_failures: Vec<Masked>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_failed: Vec<Failing>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

fn is_zero(number: &usize) -> bool {
    *number == 0
}

pub fn json(
    targets: &[Target],
    config: &Config,
    signal: Option<i32>,
) -> io::Result<(RunData, bool, Option<Vec<String>>)> {
    let extent = |target: &Target| target.is_open().then(|| target.extent()).transpose();
    let mut extents: Vec<_> = targets.iter().map(extent).collect::<io::Result<_>>()?;
    let mut render = |index: usize, max| {
        let target: &Target = &targets[index];
        match &mut extents[index] {
            Some((parts, extent)) => target.last_lines(parts, max, extent),
            None => Ok(target.body(max, |_| 0)),
        }
    };
    let mut bodies = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        bodies.push(render(index, target.max_chars(config))?);
    }
    let max_total_chars = max_total_chars(targets, config);
    let wanted: Vec<usize> = bodies
        .iter()
        .map(|body| body.text.chars().count())
        .collect();
    if wanted.iter().sum::<usize>() > max_total_chars {
        let (mut shares, mut left) = (vec![0; targets.len()], max_total_chars);
        for group in by_standing(targets) {
            share_out(&group, &wanted, &mut shares, &mut left);
        }
        for (index, body) in bodies.iter_mut().enumerate() {
            if shares[index] < wanted[index] {
                *body = render(index, shares[index])?;
            }
        }
    }
    let cut: Vec<usize> = (0..bodies.len())
        .filter(|index| bodies[*index].is_truncated)
        .collect();
    let open: Vec<&Target> = targets.iter().filter(|target| target.is_open()).collect();
    let next = match cut[..] {
        _ if !open.is_empty() => Some(wait_words(&open)),
        [index] => Some(next(targets[index].run, &bodies[index])),
        _ => None,
    };
    let results = targets.iter().zip(bodies).zip(extents);
    let results = results.map(|((target, body), extent)| RunResult {
        next_line: extent.map(|(_, extent)| extent.last + 1),
        silent_ms: target.silent_ms(),
        run: target.run,
        job: target.job.clone(),
        slot: target.slot.clone(),
        dir: target.dir.clone(),
        status: target.outcome.status,
        exit_code: match target.outcome.status {
            Status::Interrupted => signal.map(|_| code(&target.outcome, signal)),
            _ => target.outcome.code(),
        },
        mismatch: target.mismatch(),
        signal: target.outcome.signal.clone(),
        duration_ms: target.outcome.duration_ms,
        truncated: body.is_truncated,
        omitted_lines: body.omitted_lines(),
        error_lines: body.error_lines,
        error_lines_shown: body.error_lines_shown,
        failed_tests: body.failed_tests,
        failed_tests_unlisted: body.unlisted,
        reasons_left_out: body.reasons_left_out,
        log: target.log.to_string_lossy().into_owned(),
        masked_failures: target.outcome.masked_failures.clone(),
        also_failed: target.also_failed.clone(),
        notes: target.notes_in_json(&body),
        output: body.text,
    });
    let data = RunData {
        exit_code: exit_code(targets, signal),
        results: results.collect(),
    };
    Ok((data, !cut.is_empty(), next))
}

pub fn next(run: u64, body: &Body) -> Vec<String> {
    let run = match body.gap() {
        Some((start, end)) => vec![format!("{run}:{start}-{end}")],
        None => vec![run.to_string(), "--raw".to_owned()],
    };
    let words = ash_words().into_iter().chain(["log".to_owned()]);
    words.chain(run).collect()
}
