use std::time::Instant;

use ash::background::{self, NewJob};
use ash::capture::Mode;
use ash::config::Config;
use ash::config::variable;
use ash::jobs;
use ash::model::Error;
use ash::output::Target;
use ash::protocol::Job;
use ash::rerun;
use ash::session::{Session, State};
use ash::text::ash;
use ash::unresolved::{self, Failing};

use super::background::{begin, not_set};
use super::run::execute;
use super::{Context, Response, input};
use crate::cli::{AgainArgs, HowArgs};

pub fn again(context: &Context, args: AgainArgs, called_at: Instant) -> Result<Response, Error> {
    let given = args.how.limits(&context.limits)?;
    let session = context.session()?;
    let state = session.state()?;
    let which = args.which.unwrap_or(rerun::Which::Latest);
    let chosen = rerun::chosen(&which, &session, &state)?;
    let records = chosen.records.into_iter();
    let jobs: Vec<Job> = records.map(|record| record.job).collect();
    let places = jobs.iter().map(|job| rerun::place(job, &state));
    let mut places = places.collect::<Result<Vec<_>, _>>()?;
    let missing = background::missing(&jobs[0])?;
    let mark = |target: &mut Target, job: &Job| {
        target.command = Some(job.script.source());
        target.repeats = Some(job.run);
        target.without.clone_from(&chosen.without);
        target.outcome.notes.extend(chosen.note.clone());
        if !missing.is_empty() {
            let command = ash(&format!("again {}", job.run));
            let note = not_set(&missing, "the command", &command);
            target.outcome.notes.push(note);
        }
    };
    let first = &jobs[0];

    if let (Some(name), Some(ready)) = (&first.name, &first.ready) {
        if first.takes_stdin {
            let message = format!("{name} has read an input, which is not kept");
            return Err(Error::usage(message));
        }
        if args.how != HowArgs::default() {
            let message = format!(
                "{name} is a job of 'ash start', which takes only --json, --max-chars and --session"
            );
            return Err(Error::usage(message));
        }
        let config = Config::resolve(&context.limits, variable)?;
        let job = NewJob {
            name: name.clone(),
            place: places.remove(0),
            script: first.script.clone(),
            ready: ready.clone(),
            input: None,
        };
        return begin(context, "again", &session, job, &config, |target| {
            mark(target, first)
        });
    }

    let input = input::choose(args.how.stdin, &first.script, places.len())?;
    if first.takes_stdin && !input.is_given() {
        let message = format!(
            "#{0} has read an input, which is not kept; give it again, as in: ash again {0} < FILE",
            first.run
        );
        return Err(Error::usage(message));
    }
    let request = jobs::Run {
        places,
        script: first.script.clone(),
        takes_stdin: input.is_given(),
        capture: Mode::Merged,
        options: given.or(first.options.clone()),
        called_at,
    };
    execute(
        context,
        "again",
        (&session, &state),
        request,
        &args.how,
        |targets| {
            input::add_note(input, &mut targets[0]);
            for (target, job) in targets.iter_mut().zip(&jobs) {
                mark(target, job);
            }
            targets[0].also_failed = also_failed(&which, targets, &session, &state);
        },
    )
}

fn also_failed(
    which: &rerun::Which,
    targets: &[Target],
    session: &Session,
    state: &State,
) -> Vec<Failing> {
    let new: Vec<u64> = targets.iter().map(|target| target.run).collect();
    unresolved::besides(&new, session, state, |record| match which {
        rerun::Which::Latest => session.is_own(&record.job),
        rerun::Which::In(_) => true,
        rerun::Which::Run(_) => false,
    })
}
