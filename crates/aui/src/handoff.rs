use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::backend::Target;
use crate::failure::{Code, Failure};
use crate::store;

const KEPT_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const POLL: Duration = Duration::from_millis(250);
const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Passed,
    Rejected,
    Cancelled,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Handoff {
    pub id: String,
    pub target: Target,
    pub message: String,
    pub state: State,
    pub comment: Option<String>,
    pub answered_by: Option<String>,
    pub asked_ms: u64,
    pub expires_ms: u64,
    pub closed_ms: Option<u64>,
}

fn path(id: &str) -> Result<PathBuf, Failure> {
    Ok(store::folder_for("handoffs")?.join(format!("{id}.json")))
}

pub fn is_id(text: &str) -> bool {
    text.len() == 5
        && text.starts_with('h')
        && text.bytes().skip(1).all(|byte| LETTERS.contains(&byte))
}

fn new_id() -> String {
    let mut seed = store::now_ms() ^ (u64::from(std::process::id()) << 32);
    let mut id = "h".to_owned();
    for _ in 0..4 {
        seed = seed
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        id.push(char::from(LETTERS[(seed >> 33) as usize % LETTERS.len()]));
    }
    id
}

fn as_of_now(mut handoff: Handoff) -> Handoff {
    if handoff.state == State::Waiting && handoff.expires_ms <= store::now_ms() {
        handoff.state = State::Expired;
        handoff.closed_ms = Some(handoff.expires_ms);
    }
    handoff
}

pub fn all() -> Result<Vec<Handoff>, Failure> {
    let folder = store::folder_for("handoffs")?;
    let files = fs::read_dir(&folder).into_iter().flatten().flatten();
    let paths = files.map(|file| file.path());
    let paths = paths.filter(|path| path.extension().is_some_and(|end| end == "json"));
    let handoffs = paths.filter_map(|path| store::read::<Handoff>(&path).ok().flatten());
    let mut handoffs: Vec<Handoff> = handoffs.map(as_of_now).collect();
    handoffs.sort_by_key(|handoff| handoff.asked_ms);
    Ok(handoffs)
}

pub fn waiting() -> Result<Vec<Handoff>, Failure> {
    let mut handoffs = all()?;
    handoffs.retain(|handoff| handoff.state == State::Waiting);
    Ok(handoffs)
}

pub fn waiting_for(target: &Target) -> Result<Option<Handoff>, Failure> {
    let mut handoffs = waiting()?.into_iter();
    Ok(handoffs.find(|handoff| handoff.target.id == target.id))
}

pub fn get(id: &str) -> Result<Handoff, Failure> {
    let known = is_id(id).then(|| store::read(&path(id)?)).transpose()?;
    known.flatten().map(as_of_now).ok_or_else(|| {
        let message = format!("there is no handoff '{id}'");
        Failure::new(Code::Usage, message).next("aui status")
    })
}

pub fn ask(target: Target, message: String, lasts: Duration) -> Result<Handoff, Failure> {
    let folder = store::folder_for("handoffs")?;
    let _lock = store::lock(&folder.join("lock"))?;
    if let Some(open) = waiting_for(&target)? {
        return Err(busy(&open));
    }
    let now = store::now_ms();
    for old in all()? {
        if old.closed_ms.is_some_and(|closed| closed + KEPT_MS < now) {
            let _ = fs::remove_file(path(&old.id)?);
        }
    }
    let id = loop {
        let id = new_id();
        if !path(&id)?.exists() {
            break id;
        }
    };
    let handoff = Handoff {
        id,
        target,
        message,
        state: State::Waiting,
        comment: None,
        answered_by: None,
        asked_ms: now,
        expires_ms: now + lasts.as_millis() as u64,
        closed_ms: None,
    };
    store::write(&path(&handoff.id)?, &handoff)?;
    Ok(handoff)
}

pub fn busy(open: &Handoff) -> Failure {
    let message = format!(
        "{} is in the hands of a person, so nothing was done: handoff {} waits for an answer",
        open.target.id, open.id
    );
    Failure::new(Code::WaitHuman, message).next(format!("aui wait {}", open.id))
}

pub fn close(
    id: &str,
    state: State,
    comment: Option<String>,
    by: &str,
) -> Result<Handoff, Failure> {
    let folder = store::folder_for("handoffs")?;
    let _lock = store::lock(&folder.join("lock"))?;
    let mut handoff = get(id)?;
    if handoff.state != State::Waiting {
        let message = format!("handoff {id} is closed already: {}", handoff.state.name());
        return Err(Failure::new(Code::HandoffClosed, message));
    }
    handoff.state = state;
    handoff.comment = comment.filter(|comment| !comment.trim().is_empty());
    handoff.answered_by = Some(by.to_owned());
    handoff.closed_ms = Some(store::now_ms());
    store::write(&path(id)?, &handoff)?;
    Ok(handoff)
}

pub fn wait(id: &str, limit: Duration) -> Result<Handoff, Failure> {
    let start = Instant::now();
    loop {
        let handoff = get(id)?;
        if handoff.state != State::Waiting || start.elapsed() >= limit {
            return Ok(handoff);
        }
        std::thread::sleep(POLL.min(limit.saturating_sub(start.elapsed())));
    }
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Passed => "passed",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}
