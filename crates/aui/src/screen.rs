use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

const MAX_TEXT: usize = 200;
const MAX_INDENT: usize = 8;
const MAX_CHANGES: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    #[serde(default)]
    pub depth: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    #[serde(default)]
    pub is_control: bool,
    #[serde(default)]
    pub is_offscreen: bool,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub handle: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    pub fn within(self, screen: Self) -> Option<Self> {
        let left = self.x.max(screen.x);
        let top = self.y.max(screen.y);
        let right = (self.x + self.width).min(screen.x + screen.width);
        let bottom = (self.y + self.height).min(screen.y + screen.height);
        (right > left && bottom > top).then_some(Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    pub fn center(self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub app: String,
    pub title: String,
    pub nodes: Vec<Node>,
    pub is_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Frame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

pub fn is_secret(states: &[String], role: &str) -> bool {
    role.starts_with("Secure")
        || states
            .iter()
            .any(|state| state == "secure" || state == "password")
}

pub fn quoted(text: &str) -> String {
    let short: String = text.chars().take(MAX_TEXT).collect();
    let quoted = serde_json::to_string(&short).unwrap_or_default();
    match text.chars().count() {
        count if count > MAX_TEXT => format!("{quoted}... ({count} characters)"),
        _ => quoted,
    }
}

impl Node {
    fn base(&self) -> String {
        let id = self.id.as_deref().unwrap_or_default();
        [&self.part, &self.path, &self.role, &self.label, id].join("\u{1f}")
    }

    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.number.map(|number| format!("e{number}")));
        parts.push(format!("[{}]", self.role));
        if !self.label.is_empty() {
            parts.push(quoted(&self.label));
        } else if let Some(id) = &self.id {
            parts.push(format!("#{id}"));
        }
        if is_secret(&self.states, &self.role) {
            parts.push("value=(hidden)".to_owned());
        } else if let Some(value) = self.value.as_ref().filter(|value| **value != self.label) {
            parts.push(format!("value={}", quoted(value)));
        }
        if !self.states.is_empty() {
            parts.push(format!("({})", self.states.join(", ")));
        }
        parts.join(" ")
    }
}

impl Screen {
    pub fn give_keys(&mut self) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        let bases: Vec<String> = self.nodes.iter().map(Node::base).collect();
        for base in &bases {
            *counts.entry(base.clone()).or_default() += 1;
        }
        let mut anchor = String::new();
        let mut ordinals: HashMap<String, usize> = HashMap::new();
        for (node, base) in self.nodes.iter_mut().zip(bases) {
            if counts[&base] == 1 {
                node.key.clone_from(&base);
                anchor = base;
                ordinals.clear();
                continue;
            }
            let ordinal = ordinals.entry(base.clone()).or_default();
            *ordinal += 1;
            node.key = format!("{base}\u{1e}{ordinal}\u{1e}{anchor}");
        }
    }

    pub fn number(&mut self, before: Option<&Self>, next: &mut u32) {
        let known: HashMap<&str, u32> = before
            .iter()
            .flat_map(|screen| &screen.nodes)
            .filter_map(|node| Some((node.key.as_str(), node.number?)))
            .collect();
        for node in self.nodes.iter_mut().filter(|node| node.is_control) {
            node.number = known.get(node.key.as_str()).copied().or_else(|| {
                *next += 1;
                Some(*next)
            });
        }
    }

    pub fn find(&self, number: u32) -> Option<&Node> {
        self.nodes.iter().find(|node| node.number == Some(number))
    }

    fn shown(&self, all: bool) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .filter(move |node| all || !node.is_offscreen)
    }

    pub fn looks_like(&self, other: &Self) -> bool {
        let lines = |screen: &Self| -> Vec<String> {
            let lines = screen.shown(false).map(|node| {
                let node = Node {
                    number: None,
                    ..node.clone()
                };
                node.text()
            });
            lines.collect()
        };
        self.app == other.app && self.title == other.title && lines(self) == lines(other)
    }

    pub fn outline(&self, all: bool, find: Option<&str>, max_chars: usize) -> Outline {
        let wanted = find.map(str::to_lowercase);
        let matches = |node: &&Node| match &wanted {
            Some(wanted) => node.text().to_lowercase().contains(wanted),
            None => true,
        };
        let nodes: Vec<&Node> = self.shown(all).filter(matches).collect();
        let hidden = self.nodes.iter().filter(|node| node.is_offscreen).count();
        let mut text = String::new();
        let mut part = "";
        let mut shown = 0;
        let mut length = 0;
        for node in &nodes {
            let mut line = String::new();
            if node.part != part {
                part = &node.part;
                line = format!("{part}:\n");
            }
            let indent = match find {
                Some(_) => 0,
                None => node.depth.min(MAX_INDENT),
            };
            line += &format!("{}{}\n", "  ".repeat(indent), node.text());
            length += line.chars().count();
            if length > max_chars && shown > 0 {
                break;
            }
            text += &line;
            shown += 1;
        }
        let left = &nodes[shown..];
        let controls = left.iter().filter(|node| node.is_control).count();
        if nodes.is_empty() {
            text += match find {
                Some(_) => "nothing has this text\n",
                None => "no controls or text can be read here\n",
            };
        }
        Outline {
            text,
            left: left.len(),
            left_controls: controls,
            hidden: if all { 0 } else { hidden },
        }
    }

    pub fn changes_since(&self, before: &Self) -> Option<Vec<String>> {
        let lines = |screen: &Self| -> Vec<(String, String)> {
            let nodes = screen.shown(false);
            nodes.map(|node| (node.key.clone(), node.text())).collect()
        };
        let (old, new) = (lines(before), lines(self));
        let old_by_key: HashMap<&str, &str> = old
            .iter()
            .map(|(key, text)| (key.as_str(), text.as_str()))
            .collect();
        let new_keys: HashSet<&str> = new.iter().map(|(key, _)| key.as_str()).collect();
        let mut changes = Vec::new();
        if before.app != self.app || before.title != self.title {
            changes.push(format!(
                "~ now {} {}",
                quoted(&self.app),
                quoted(&self.title)
            ));
        }
        let gone = old
            .iter()
            .filter(|(key, _)| !new_keys.contains(key.as_str()));
        changes.extend(gone.map(|(_, text)| format!("- {text}")));
        for (key, text) in &new {
            match old_by_key.get(key.as_str()) {
                None => changes.push(format!("+ {text}")),
                Some(old) if old != text => changes.push(format!("~ {text}")),
                Some(_) => {}
            }
        }
        (changes.len() <= MAX_CHANGES).then_some(changes)
    }
}

pub struct Outline {
    pub text: String,
    pub left: usize,
    pub left_controls: usize,
    pub hidden: usize,
}
