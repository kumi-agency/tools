use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use arc::config::Node;
use arc::files;
use arc::model::{Error, printable};
use arc::names::name_of;
use arc::pushed::{self, Push};
use arc::request::Origin;
use arc::tree::{self, Choice, Entry, What};
use ash::text::{Text, command_line, listed};
use serde_json::{Value, json};

use super::files::{entries, sums_of};
use super::report::One;
use super::{Context, Place};

const PATIENCE: Duration = match cfg!(debug_assertions) {
    true => Duration::from_secs(10),
    false => Duration::from_millis(250),
};
const NAMED: usize = 3;
const LISTED: usize = 20;

struct Check {
    node: String,
    push: Push,
    command: Vec<String>,
}

struct Group {
    from: PathBuf,
    include: Vec<String>,
    exclude: Vec<String>,
    known: Vec<Entry>,
    checks: Vec<usize>,
}

#[derive(Default)]
pub struct Watch {
    pub origins: BTreeMap<String, Vec<Origin>>,
    checks: Vec<Check>,
    changes: Option<Receiver<(Vec<usize>, Vec<Text>)>>,
}

pub struct Unpushed {
    nodes: Vec<String>,
    files: Vec<Text>,
    from: PathBuf,
    commands: Vec<Vec<String>>,
}

impl Watch {
    pub fn start(
        context: &Context,
        nodes: &[(String, Node)],
        place: &Place,
        script: Option<&Path>,
    ) -> Self {
        let mut watch = Self::default();
        let Ok(mut here) = context.here() else {
            return watch;
        };
        here.named = place.named.clone();
        let name = place.name.as_deref();
        for (node, peer) in nodes {
            let pushes = pushed::to(node, &peer.ssh);
            let latest = here.latest(&pushes);
            let command = |push: &Push, name: Option<&str>| -> Vec<String> {
                let words = context.words().into_iter();
                words.chain(here.command(push, node, name)).collect()
            };
            let own_place = |push: &Push| {
                let own = Push {
                    to: "@".to_owned(),
                    ..push.clone()
                };
                let can_be = push.from.as_path() == here.top && name_of(&push.to).is_none();
                can_be.then(|| command_line(&command(&own, Some("@"))))
            };
            let origin = |push: &&Push| Origin {
                dir: push.dir.clone(),
                path: push.from.shown().into_owned(),
                state: push.state.clone(),
                push: command_line(&command(push, name)),
                own_place: own_place(push),
            };
            let origins = latest.iter().map(origin).collect();
            watch.origins.insert(node.clone(), origins);
            let (workdir, is_windows) = (peer.workdir(), peer.platform.is_windows());
            let dir = pushed::around(&pushes, &place.path, workdir, is_windows);
            if let Some(push) = latest.iter().find(|push| Some(&*push.dir) == dir) {
                watch.checks.push(Check {
                    node: node.clone(),
                    push: (*push).clone(),
                    command: command(push, name),
                });
            }
        }
        watch.look(script.map(Path::to_owned));
        watch
    }

    fn look(&mut self, script: Option<PathBuf>) {
        if self.checks.is_empty() {
            return;
        }
        let pushes = self.checks.iter();
        let pushes: Vec<(String, Push)> = pushes
            .map(|check| (check.node.clone(), check.push.clone()))
            .collect();
        let (sender, changes) = mpsc::channel();
        self.changes = Some(changes);
        thread::spawn(move || {
            let script = script.and_then(|script| files::canonical(&script).ok());
            for group in Group::of(&pushes) {
                let mut changed = group.changed().unwrap_or_default();
                changed.retain(|path| Some(group.from.join(path.as_path())) != script);
                if sender.send((group.checks, changed)).is_err() {
                    return;
                }
            }
        });
    }

    pub fn finish(self, all: &[One]) -> Vec<Unpushed> {
        let until = Instant::now() + PATIENCE;
        let mut found: Vec<Unpushed> = Vec::new();
        let Some(changes) = self.changes else {
            return found;
        };
        let next = || {
            let left = until.saturating_duration_since(Instant::now());
            changes.recv_timeout(left).ok()
        };
        for (checks, changed) in std::iter::from_fn(next) {
            for Check {
                node,
                push,
                command,
            } in checks.iter().map(|index| &self.checks[*index])
            {
                let has_run = |one: &One| one.node == *node && one.came.has_run();
                let is_over = changed.is_empty() && push.is_compared;
                if is_over || !all.iter().any(has_run) {
                    continue;
                }
                let files = pushed::without_restless(node, push, &changed);
                let files = files.ok().flatten().unwrap_or_default();
                if files.is_empty() {
                    continue;
                }
                let from = push.from.as_path();
                let is_same = |other: &&mut Unpushed| other.from == from && other.files == files;
                let at = match found.iter_mut().find(is_same) {
                    Some(same) => same,
                    None => found.push_mut(Unpushed {
                        nodes: Vec::new(),
                        files,
                        from: from.to_owned(),
                        commands: Vec::new(),
                    }),
                };
                at.nodes.push(node.clone());
                at.commands.push(command.clone());
            }
        }
        found
    }
}

impl Group {
    fn of(pushes: &[(String, Push)]) -> Vec<Self> {
        let mut groups: Vec<Group> = Vec::new();
        for (index, (node, push)) in pushes.iter().enumerate() {
            let Some(known) = pushed::entries(node, push) else {
                continue;
            };
            let is_same = |group: &&mut Self| {
                group.from == push.from.as_path()
                    && (&group.include, &group.exclude) == (&push.include, &push.exclude)
                    && group.known == known
            };
            match groups.iter_mut().find(is_same) {
                Some(group) => group.checks.push(index),
                None => groups.push(Self {
                    from: push.from.clone().into(),
                    include: push.include.clone(),
                    exclude: push.exclude.clone(),
                    known,
                    checks: vec![index],
                }),
            }
        }
        groups
    }

    fn changed(&self) -> Result<Vec<Text>, Error> {
        if !self.from.is_dir() || self.is_as_pushed()? {
            return Ok(Vec::new());
        }
        let (now, _) = entries(&self.from, &self.include, &self.exclude)?;
        if now.is_empty() {
            return Ok(Vec::new());
        }
        let known: HashMap<&Text, &What> = pairs(&self.known).collect();
        let is_new = |(path, what): &(&Text, &What)| known.get(path) != Some(what);
        let mut changed: Vec<Text> = pairs(&now)
            .filter(is_new)
            .map(|(path, _)| path.clone())
            .collect();
        let now: HashSet<&Text> = now.iter().map(|entry| &entry.path).collect();
        let missing = self.known.iter().map(|entry| &entry.path);
        let missing: Vec<Text> = missing
            .filter(|path| !now.contains(path))
            .cloned()
            .collect();
        let are_there = tree::are_there(&self.from, &missing);
        let gone = missing.into_iter().zip(are_there);
        changed.extend(gone.filter(|(_, is_there)| !is_there).map(|(path, _)| path));
        changed.sort_unstable();
        Ok(changed)
    }

    fn is_as_pushed(&self) -> Result<bool, Error> {
        if !self.include.is_empty() {
            return Ok(false);
        }
        let known: HashMap<&Text, &What> = pairs(&self.known).collect();
        let choice = Choice::new(&self.from, &[], &self.exclude)?;
        let found = tree::list_without_git(&self.from, &choice)?;
        let is_known = |path: &PathBuf| known.contains_key(&tree::portable(path));
        if !found.iter().all(is_known) {
            return Ok(false);
        }
        let paths = known.keys().map(|path| path.as_path().to_owned()).collect();
        let (now, _) = tree::scan(&self.from, paths, Some(&sums_of(&self.from)?))?;
        let is_same = |(path, what): (&Text, &What)| known.get(path) == Some(&what);
        Ok(now.len() == known.len() && pairs(&now).all(is_same))
    }
}

fn pairs(entries: &[Entry]) -> impl Iterator<Item = (&Text, &What)> {
    entries.iter().map(|entry| (&entry.path, &entry.what))
}

impl Unpushed {
    fn is_gone(&self, file: &Text) -> bool {
        let path = self.from.join(file.as_path());
        path.symlink_metadata().is_err()
    }

    pub fn text(&self) -> String {
        let name = |file: &Text| {
            let end = if self.is_gone(file) { " (deleted)" } else { "" };
            tree::shown(file.as_path()) + end
        };
        let mut names: Vec<String> = self.files.iter().take(NAMED).map(name).collect();
        let count = self.files.len();
        if count > NAMED {
            names.push(format!("{} more", count - NAMED));
        }
        let (what, it) = match count {
            1 => ("1 file".to_owned(), "it"),
            _ => (format!("{count} files"), "them"),
        };
        let others = match &self.nodes[1..] {
            [] => String::new(),
            others => format!(", and likewise for {}", listed(others)),
        };
        printable(&format!(
            "{what} changed here since the last push to {}: {}; to send {it}: {}{others}",
            listed(&self.nodes),
            listed(&names),
            command_line(&self.commands[0]),
        ))
    }

    pub fn json(&self) -> Value {
        let files = self.files.iter().take(LISTED);
        json!({
            "nodes": self.nodes,
            "count": self.files.len(),
            "files": files.map(|file| file.shown()).collect::<Vec<_>>(),
            "push": self.commands,
        })
    }
}
