use std::collections::HashSet;

use serde::Serialize;

use crate::chosen::{self, Repeated};
use crate::failures::Finder;
use crate::fold;
use crate::protocol::Status;
use crate::record::Record;
use crate::rerun::{self, MAX_END_BYTES, MAX_LOOKED_AT};
use crate::secrets::Secrets;
use crate::session::{Session, State};
use crate::text::ash;
use crate::verdict::{Runner, Watched, is_within};

const MAX_NAMED: usize = 2;
const MAX_COMMAND: usize = 80;
const MIN_WORD: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failing {
    pub run: u64,
    pub command: String,
}

pub fn note(failing: &[Failing]) -> Option<String> {
    let named = failing.iter().take(MAX_NAMED);
    let named = named.map(|Failing { run, command }| {
        format!("#{run} {command} ({})", ash(&format!("again {run}")))
    });
    let named: Vec<String> = named.collect();
    let more = match failing.len().saturating_sub(MAX_NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let named = named.join(", ");
    (!failing.is_empty()).then(|| format!("also failed, not run again: {named}{more}"))
}

pub fn besides(
    new: &[u64],
    session: &Session,
    state: &State,
    is_asked: impl Fn(&Record) -> bool,
) -> Vec<Failing> {
    let Some(latest) = new.first().and_then(|run| session.load(*run)) else {
        return Vec::new();
    };
    let area = rerun::area(&latest, state);
    let runs = session.runs().into_iter();
    let runs = runs.take_while(|run| *run >= state.first_run);
    let records = runs.take(MAX_LOOKED_AT).filter_map(|run| session.load(run));
    let mut later: Vec<Run> = Vec::new();
    let mut found = Vec::new();
    for record in records {
        let is_new = new.contains(&record.job.run);
        if rerun::area(&record, state) != area || !is_new && !is_asked(&record) {
            continue;
        }
        let run = Run::of(record);
        if !is_new && run.record.has_failed() && run.is_test() && !run.is_settled(&later) {
            found.push(run.failing());
        }
        later.push(run);
    }
    found
}

struct Run {
    record: Record,
    runners: Vec<Runner>,
}

impl Run {
    fn of(record: Record) -> Self {
        let runners = Watched::of(&record.job.script).runners;
        Self { record, runners }
    }

    fn failing(&self) -> Failing {
        let job = &self.record.job;
        let command = job.script.source().replace('\n', " ");
        let command = Secrets::of(&job.place).hide(&command).into_owned();
        Failing {
            run: job.run,
            command: ard::budget::elide_middle(&command, MAX_COMMAND).into_owned(),
        }
    }

    fn is_test(&self) -> bool {
        let is_possible = chosen::repeated(&self.record.job.script) != Repeated::Nothing;
        is_possible
            && (self.runners.iter().any(Runner::is_named_as_test)
                || rerun::has_tested(&self.record))
    }

    fn is_settled(&self, later: &[Self]) -> bool {
        let dir = self.record.job.place.dir.as_path();
        let later = later.iter().filter(|later| {
            let status = later.record.outcome.status;
            (later.record.is_open() || status == Status::Exited)
                && dir.starts_with(later.record.job.place.dir.as_path())
        });
        let later: Vec<&Self> = later.collect();
        later.iter().any(|later| later.covers(self)) || self.has_passed_by_name(&later)
    }

    fn covers(&self, earlier: &Self) -> bool {
        if self.record.job.script == earlier.record.job.script {
            return true;
        }
        let has_passed = self.record.outcome.is_ok();
        let covers = |runner: &Runner| {
            self.runners
                .iter()
                .any(|own| own.is_as_wide_as(runner) || has_passed && own.is_whole_suite())
        };
        !earlier.runners.is_empty() && earlier.runners.iter().all(covers)
    }

    fn has_passed_by_name(&self, later: &[&Self]) -> bool {
        let end = fold::plain_end(self.record.job.log.as_path(), MAX_END_BYTES);
        let mut finder = Finder::default();
        for (number, line) in end.unwrap_or_default().0.lines().enumerate() {
            finder.take(number, line);
        }
        let own: HashSet<&String> = self.runners.iter().flat_map(|own| &own.words).collect();
        let passed = later.iter().filter(|later| later.record.outcome.is_ok());
        let words = passed
            .flat_map(|later| &later.runners)
            .flat_map(Runner::plain);
        let words: Vec<&String> = words
            .filter(|word| word.len() >= MIN_WORD && !own.contains(word))
            .collect();
        let has_passed = |name: &str| {
            let mut words = words.iter();
            words.any(|word| name.contains(word.as_str()) || is_within(name, word))
        };
        let failed = finder.finish();
        !failed.is_empty() && failed.iter().all(|failed| has_passed(&failed.name))
    }
}
