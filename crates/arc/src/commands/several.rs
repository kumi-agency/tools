use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, Scope};
use std::time::Duration;

use arc::client::{Errand, How, Peer};
use arc::config::Node;
use arc::files;
use arc::model::{Error, ErrorCode, exit};
use arc::names::JobName;
use arc::proto::Lost;
use arc::request::{self, Answer, Job, Reply, Request};
use ash::process::{STOP_SIGNALS, on_first_signal, watch_signals};

use super::Context;
use super::jobs::DEFAULT_GRACE;
use super::report::{Came, One, Standing};

pub const GLANCE: Duration = Duration::from_millis(300);

pub struct Order<'a> {
    pub nodes: Vec<(String, Node)>,
    pub at_once: usize,
    pub fails_fast: bool,
    pub request: &'a (dyn Fn(&str, &Node, String) -> Result<request::Run, Error> + Sync),
    pub wait: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Waiting,
    Asked,
    Runs(u64),
    Never,
    Over(u64),
}

struct Place {
    node: String,
    request: String,
    step: Step,
    is_ended: bool,
}

impl Place {
    fn job(&self) -> Job {
        match self.step {
            Step::Runs(run) | Step::Over(run) => Job::Number(run),
            _ => Job::Request(self.request.clone()),
        }
    }

    fn name(&self) -> String {
        let (node, job) = (self.node.clone(), self.job());
        JobName { node, job }.shown()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Halt {
    Failed(String),
    Unknown(String),
}

impl Halt {
    fn reason(&self) -> String {
        match self {
            Self::Failed(name) => format!("because {name} has failed"),
            Self::Unknown(name) => {
                format!("because {name} still runs, and with --fail-fast it has to succeed first")
            }
        }
    }
}

struct Board {
    state: Mutex<State>,
    fails_fast: bool,
    words: String,
}

struct State {
    places: Vec<Place>,
    queue: VecDeque<usize>,
    halt: Option<Halt>,
}

impl Board {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Option<usize> {
        let mut state = self.lock();
        match state.halt {
            Some(_) => None,
            None => state.queue.pop_front(),
        }
    }

    fn may_start(&self, index: usize) -> bool {
        let mut state = self.lock();
        let may_start = !matches!(state.halt, Some(Halt::Failed(_)));
        state.places[index].step = match may_start {
            true => Step::Asked,
            false => Step::Never,
        };
        may_start
    }

    fn has_started(&self, index: usize, run: u64) -> bool {
        let mut state = self.lock();
        let has_failed = matches!(state.halt, Some(Halt::Failed(_)));
        let place = &mut state.places[index];
        let is_news = place.step != Step::Runs(run);
        place.step = Step::Runs(run);
        place.is_ended |= has_failed;
        has_failed && is_news
    }

    fn has_come(&self, index: usize, standing: Standing) -> Vec<usize> {
        let mut state = self.lock();
        let place = &mut state.places[index];
        place.step = match (standing, place.step) {
            (Standing::Open, step) => step,
            (_, Step::Runs(run)) => Step::Over(run),
            _ => Step::Never,
        };
        let name = place.node.clone();
        let has_failed = matches!(state.halt, Some(Halt::Failed(_)));
        if !self.fails_fast || has_failed {
            return Vec::new();
        }
        match standing {
            Standing::Failed => state.halt = Some(Halt::Failed(name)),
            Standing::Open => {
                state.halt.get_or_insert(Halt::Unknown(name));
                return Vec::new();
            }
            _ => return Vec::new(),
        }
        let mut ended = Vec::new();
        for (index, place) in state.places.iter_mut().enumerate() {
            if matches!(place.step, Step::Runs(_)) {
                place.is_ended = true;
                ended.push(index);
            }
        }
        ended
    }

    fn reason(&self) -> String {
        let halt = self.lock().halt.clone();
        halt.map_or_else(String::new, |halt| halt.reason())
    }

    fn leave(&self, signal: i32) -> ! {
        let state = self.lock();
        let _ = io::stderr().write_all(self.farewell(&state.places).as_bytes());
        std::process::exit(exit::SIGNAL_BASE + signal);
    }

    fn farewell(&self, places: &[Place]) -> String {
        let words = &self.words;
        let names = |is_it: &dyn Fn(&Place) -> bool| -> Vec<String> {
            let places = places.iter().filter(|place| is_it(place));
            places.map(Place::name).collect()
        };
        let running = names(&|place| matches!(place.step, Step::Runs(_)));
        let known = names(&|place| matches!(place.step, Step::Runs(_) | Step::Over(_)));
        let unsure = names(&|place| place.step == Step::Asked);
        let nowhere = |place: &&Place| matches!(place.step, Step::Waiting | Step::Never);
        let nowhere: Vec<&str> = places
            .iter()
            .filter(nowhere)
            .map(|place| &*place.node)
            .collect();
        let mut text = match (&running[..], &unsure[..]) {
            ([], []) if known.is_empty() => {
                return "[arc] interrupted; nothing was run\n".to_owned();
            }
            ([], []) => "[arc] interrupted\n".to_owned(),
            ([], _) => "[arc] interrupted; the command may not have started\n".to_owned(),
            ([one], _) => format!("[arc] interrupted, but {one} goes on\n"),
            (all, _) => format!("[arc] interrupted, but {} go on\n", all.join(", ")),
        };
        if !known.is_empty() {
            text += &format!("      Wait: `{words} wait {}`\n", known.join(" "));
        }
        for one in &unsure {
            text += &format!("      Wait: `{words} wait {one}`\n");
        }
        if !running.is_empty() {
            text += &format!("      Stop: `{words} stop {}`\n", running.join(" "));
        }
        if !nowhere.is_empty() {
            text += &format!("      Nothing was run on {}\n", nowhere.join(", "));
        }
        text
    }
}

impl Order<'_> {
    pub fn carry_out(&self, context: &Context) -> Result<Vec<One>, Error> {
        let places = self.nodes.iter().map(|(name, _)| Place {
            node: name.clone(),
            request: files::random(),
            step: Step::Waiting,
            is_ended: false,
        });
        let board = Arc::new(Board {
            state: Mutex::new(State {
                places: places.collect(),
                queue: (0..self.nodes.len()).collect(),
                halt: None,
            }),
            fails_fast: self.fails_fast,
            words: context.words().join(" "),
        });
        let signals = watch_signals(&STOP_SIGNALS, true)
            .map_err(|error| Error::io(format!("cannot watch for signals: {error}")))?;
        on_first_signal(signals, {
            let board = Arc::clone(&board);
            move |signal| board.leave(signal)
        });

        let work = Work {
            order: self,
            context,
            board: &board,
        };
        let mut came: Vec<Option<Came>> = self.nodes.iter().map(|_| None).collect();
        let done = thread::scope(|scope| {
            let count = self.at_once.min(self.nodes.len());
            let workers: Vec<_> = (0..count)
                .map(|_| scope.spawn(|| work.go_on(scope)))
                .collect();
            let done = workers.into_iter().map(|worker| worker.join());
            let done = done.map(|done| done.expect("no panic"));
            done.flatten().collect::<Vec<_>>()
        });
        for (index, one) in done {
            came[index] = Some(one);
        }
        let reason = board.reason();
        let mut all: Vec<One> = Vec::new();
        for (index, (name, node)) in self.nodes.iter().enumerate() {
            let came = came[index].take();
            let place = &board.lock().places[index];
            all.push(One {
                node: name.clone(),
                peer: node.clone(),
                label: name.clone(),
                job: Some(place.job()),
                came: came.unwrap_or_else(|| Came::NotStarted(reason.clone())),
                notes: Vec::new(),
            });
        }
        if matches!(board.lock().halt, Some(Halt::Failed(_))) {
            end_the_rest(context, &mut all, &reason);
        }
        Ok(all)
    }
}

struct Work<'a> {
    order: &'a Order<'a>,
    context: &'a Context,
    board: &'a Board,
}

impl Work<'_> {
    fn go_on<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>) -> Vec<(usize, Came)> {
        let mut done = Vec::new();
        while let Some(index) = self.board.take() {
            let mut came = self.attend(scope, index);
            let is_ended = self.board.lock().places[index].is_ended;
            if is_ended && came.is_stopped() {
                came = came.cancelled(self.board.reason());
            }
            for other in self.board.has_come(index, came.standing()) {
                self.end(scope, other);
            }
            done.push((index, came));
        }
        done
    }

    fn attend<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>, index: usize) -> Came {
        let Self {
            order,
            context,
            board,
        } = self;
        let (name, node) = &order.nodes[index];
        let id = board.lock().places[index].request.clone();
        let request = match (order.request)(name, node, id) {
            Ok(request) => request,
            Err(error) => return Came::Refused(error),
        };
        let errand = Errand {
            peer: Peer { name, node },
            request: &|passed| {
                let wait = order.wait.saturating_sub(passed);
                Request::Run(request::Run {
                    wait_ms: wait.max(GLANCE.min(order.wait)).as_millis() as u64,
                    ..request.clone()
                })
            },
            starts_jobs: true,
            may_start: &|| board.may_start(index),
            on_start: &|run| {
                if board.has_started(index, run) {
                    self.end(scope, index);
                }
            },
            on_note: &|note| context.note(note),
        };
        Came::of(errand.run(), || board.reason())
    }

    fn end<'scope>(&'scope self, scope: &'scope Scope<'scope, '_>, index: usize) {
        let (name, node) = &self.order.nodes[index];
        let job = self.board.lock().places[index].job();
        scope.spawn(move || {
            let _ = stop(self.context, name, node, job);
        });
    }
}

fn stop(context: &Context, name: &str, node: &Node, job: Job) -> Result<(), Error> {
    let mut connection = context.connect(name, node, How::default())?;
    let request = Request::Stop(request::Stop {
        context: context.request(name, node)?,
        jobs: vec![job],
        grace_ms: DEFAULT_GRACE.as_millis() as u64,
        is_forced: false,
    });
    connection.ask(&request).map(drop)
}

pub fn look_again(
    context: &Context,
    one: &One,
    max_chars: Option<usize>,
    shows_command: bool,
) -> Result<Answer, Error> {
    let (name, node) = (&*one.node, &one.peer);
    let mut connection = context.connect(name, node, How::default())?;
    let mut base = context.request(name, node)?;
    base.max_chars = max_chars.or(base.max_chars);
    let job = one.job.clone();
    let request = Request::Wait(request::Wait {
        context: base,
        job: job.ok_or_else(|| Error::usage("there is no job"))?,
        limit_ms: Some(0),
        shows_command,
    });
    match connection.ask(&request)? {
        Reply::Answer(answer) => Ok(answer),
        _ => Err(connection.why(Lost::Broken)),
    }
}

fn end_the_rest(context: &Context, all: &mut [One], reason: &str) {
    let open = all
        .iter_mut()
        .filter(|one| one.came.standing() == Standing::Open);
    thread::scope(|scope| {
        for one in open {
            scope.spawn(|| {
                let Some(job) = one.job.clone() else { return };
                let ended = stop(context, &one.node, &one.peer, job.clone());
                let ended = ended.and_then(|()| look_again(context, one, None, false));
                match ended {
                    Ok(answer) => {
                        let came = Came::Answer(answer);
                        one.came = match came.is_stopped() {
                            true => came.cancelled(reason.to_owned()),
                            false => came,
                        };
                    }
                    Err(error)
                        if error.code == ErrorCode::NotFound && matches!(job, Job::Request(_)) =>
                    {
                        one.came = Came::NotStarted(reason.to_owned());
                    }
                    Err(error) => one
                        .notes
                        .push(format!("it was to end {reason}, but that failed: {error}")),
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(count: usize, fails_fast: bool) -> Board {
        let place = |index: usize| Place {
            node: format!("n{index}"),
            request: format!("r{index}"),
            step: Step::Waiting,
            is_ended: false,
        };
        Board {
            state: Mutex::new(State {
                places: (0..count).map(place).collect(),
                queue: (0..count).collect(),
                halt: None,
            }),
            fails_fast,
            words: "arc".to_owned(),
        }
    }

    #[test]
    fn a_failure_ends_the_others() {
        let board = board(5, true);
        for index in 0..4 {
            assert_eq!(board.take(), Some(index));
        }
        assert!(board.may_start(0) && board.may_start(1) && board.may_start(2));
        assert!(!board.has_started(0, 7) && !board.has_started(1, 8));
        assert_eq!(board.has_come(0, Standing::Failed), [1]);
        assert!(board.has_started(2, 9));
        assert!(!board.has_started(2, 9));
        assert!(!board.may_start(3));
        assert_eq!(board.take(), None);
        assert!(board.has_come(2, Standing::Cancelled).is_empty());
        assert_eq!(board.reason(), "because n0 has failed");
    }

    #[test]
    fn only_a_failure_does_so() {
        let fast = board(3, true);
        fast.take();
        assert!(fast.has_come(0, Standing::Unreachable).is_empty());
        assert_eq!(fast.take(), Some(1));
        fast.has_come(1, Standing::Ok);
        fast.take();
        assert!(fast.has_come(2, Standing::Ok).is_empty());
        let unsure = board(3, true);
        unsure.take();
        assert!(unsure.may_start(0) && !unsure.has_started(0, 1));
        assert!(unsure.has_come(0, Standing::Open).is_empty());
        assert_eq!(unsure.take(), None);
        let slow = board(2, false);
        slow.take();
        assert!(slow.has_come(0, Standing::Failed).is_empty());
        assert_eq!(slow.take(), Some(1));
    }

    #[test]
    fn whoever_is_interrupted_learns_how_to_go_on() {
        let board = board(5, false);
        let farewell = || board.farewell(&board.lock().places);
        assert_eq!(farewell(), "[arc] interrupted; nothing was run\n");
        board.may_start(0);
        assert_eq!(
            farewell(),
            "[arc] interrupted; the command may not have started\n      \
             Wait: `arc wait n0 --request r0`\n      Nothing was run on n1, n2, n3, n4\n"
        );
        for index in 1..4 {
            board.may_start(index);
        }
        for index in 1..3 {
            board.has_started(index, 10 + index as u64);
        }
        board.has_come(2, Standing::Ok);
        board.has_come(3, Standing::Unreachable);
        assert_eq!(
            farewell(),
            "[arc] interrupted, but n1#11 goes on\n      Wait: `arc wait n1#11 n2#12`\n      \
             Wait: `arc wait n0 --request r0`\n      Stop: `arc stop n1#11`\n      \
             Nothing was run on n3, n4\n"
        );
    }
}
