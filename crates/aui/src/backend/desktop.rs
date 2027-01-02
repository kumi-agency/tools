use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::program::{Call, State};
use super::{Action, Backend, Program, Target};
use crate::failure::{Code, Delivery, Failure};
use crate::handoff;
use crate::screen::{Node, Screen};
use crate::store;

const PROGRAM: Program = Program {
    name: "agent-desktop",
    variable: "AUI_AGENT_DESKTOP",
    tested: "1.4.1",
    install: "npm install -g agent-desktop",
};
const DEPTH: &str = "60";
const READ_MS: &str = "8000";
const ACTS: [&str; 7] = [
    "Click", "SetValue", "TypeText", "Select", "Toggle", "Expand", "Collapse",
];
const SCROLLS: [&str; 7] = [
    "scrollarea",
    "table",
    "list",
    "listbox",
    "outline",
    "webarea",
    "browser",
];

pub struct Desktop {
    program: Program,
}

impl Desktop {
    pub fn new() -> Self {
        Self { program: PROGRAM }
    }

    fn call(&self, mut call: Call) -> Result<Value, Failure> {
        let home = store::folder()?.join("agent-desktop");
        call.environment = vec![
            ("AGENT_DESKTOP_HOME", Some(home.into_os_string())),
            ("AGENT_DESKTOP_SESSION", None),
            ("AGENT_DESKTOP_AGENT_ID", None),
        ];
        let acts = call.acts;
        let answer = self.program.ask(&call)?;
        let Some(mut json) = answer.json() else {
            let message = format!(
                "{} gave an answer that cannot be read: {}",
                self.program.name,
                answer.first_words()
            );
            return Err(Failure::new(unreadable(acts), message));
        };
        match json["ok"].as_bool() {
            Some(true) => Ok(json["data"].take()),
            _ => Err(failure(&json["error"], acts)),
        }
    }

    fn ask(&self, args: &[&str]) -> Result<Value, Failure> {
        self.call(Call::new(args))
    }

    fn do_it(&self, args: &[&str], input: Option<&str>) -> Result<Delivery, Failure> {
        let data = self.call(Call {
            input,
            acts: true,
            limit: Duration::from_secs(90),
            ..Call::new(args)
        })?;
        Ok(match data["disposition"]["delivery"].as_str() {
            Some("delivered_verified") => Delivery::Delivered,
            _ => Delivery::Unverified,
        })
    }

    fn part(&self, args: &[&str], part: &str, screen: &mut Screen) -> Result<(), Failure> {
        let mut all = vec!["snapshot", "--compact", "--max-depth", DEPTH];
        all.extend(["--timeout-ms", READ_MS]);
        all.extend(args);
        let data = self.ask(&all)?;
        let Some(tree) = data.get("tree").filter(|tree| tree.is_object()) else {
            let message = "agent-desktop gave no tree of the window";
            return Err(Failure::new(Code::Unavailable, message));
        };
        if data["complete"] != true {
            screen.is_complete = false;
        }
        if let Some(app) = data["app"].as_str().filter(|_| screen.app.is_empty()) {
            app.clone_into(&mut screen.app);
        }
        let inside = Inside {
            part,
            path: part.to_owned(),
            above: "",
            depth: 0,
            is_offscreen: false,
        };
        children(tree, &inside, &mut screen.nodes);
        Ok(())
    }
}

fn unreadable(acts: bool) -> Code {
    match acts {
        true => Code::CheckEffect,
        false => Code::Unavailable,
    }
}

fn failure(error: &Value, acts: bool) -> Failure {
    let code = error["code"].as_str().unwrap_or_default();
    let message = error["message"].as_str().unwrap_or("no reason was given");
    let was_not_sent = error["disposition"]["delivery"] == "not_delivered";
    let found = match code {
        "STALE_REF" | "SNAPSHOT_NOT_FOUND" | "ELEMENT_NOT_FOUND" | "AMBIGUOUS_TARGET"
        | "TREE_TOO_LARGE" => Code::RefreshView,
        "POLICY_DENIED" => Code::NeedsHeaded,
        "ACTION_FAILED" if was_not_sent && needs_front(&error["details"]) => Code::NeedsHeaded,
        "ACTION_NOT_SUPPORTED" | "PLATFORM_NOT_SUPPORTED" => Code::Unsupported,
        "PERM_DENIED" => Code::GrantPermission,
        "APP_NOT_FOUND" | "WINDOW_NOT_FOUND" => Code::ChooseTarget,
        "INVALID_ARGS" => Code::Usage,
        "ACTION_FAILED" | "TEXT_DROPPED" | "APP_UNRESPONSIVE" | "INTERNAL" | "TIMEOUT"
            if acts && was_not_sent =>
        {
            Code::RefreshView
        }
        "TIMEOUT" if acts => Code::Timeout,
        _ if acts && !was_not_sent => Code::CheckEffect,
        _ => Code::Unavailable,
    };
    let message = match message.is_empty() {
        true => code.to_owned(),
        false => message.to_owned(),
    };
    let failure = Failure::new(found, message).with_answer(error.clone());
    match found {
        Code::RefreshView | Code::CheckEffect | Code::Timeout => failure.next("aui view"),
        Code::ChooseTarget => failure.next("aui targets"),
        Code::GrantPermission => failure.next("aui status"),
        _ => failure,
    }
}

fn needs_front(details: &Value) -> bool {
    ["window_active", "process_focus"].contains(&details["check"].as_str().unwrap_or_default())
        || details["kind"] == "target_disabled_app_inactive"
}

fn is_repeated(nodes: &[Node], from: usize) -> bool {
    let (seen, new) = nodes.split_at(from);
    let is_same = |(one, other): (&Node, &Node)| one.role == other.role && one.label == other.label;
    !new.is_empty()
        && seen
            .windows(new.len())
            .any(|window| window.iter().zip(new).all(is_same))
}

struct Inside<'a> {
    part: &'a str,
    path: String,
    above: &'a str,
    depth: usize,
    is_offscreen: bool,
}

fn children(tree: &Value, inside: &Inside, nodes: &mut Vec<Node>) {
    for child in tree["children"].as_array().into_iter().flatten() {
        add(child, inside, nodes);
    }
}

fn words(value: &Value) -> Vec<String> {
    let words = value.as_array().into_iter().flatten();
    words.filter_map(Value::as_str).map(str::to_owned).collect()
}

fn add(tree: &Value, inside: &Inside, nodes: &mut Vec<Node>) {
    let role = tree["role"].as_str().unwrap_or("unknown");
    let mut states = words(&tree["states"]);
    if states.iter().any(|state| state == "hidden") || ["scrollbar", "separator"].contains(&role) {
        return;
    }
    let is_offscreen = inside.is_offscreen || states.iter().any(|state| state == "offscreen");
    states.retain(|state| state != "offscreen");
    let text = |name: &str| {
        tree[name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let label = ["name", "description", "hint"].into_iter().find_map(text);
    let label = label.unwrap_or_default();
    let handle = tree["ref_id"].as_str().unwrap_or_default();
    let actions = words(&tree["available_actions"]);
    let can = |names: &[&str]| {
        actions
            .iter()
            .any(|action| names.contains(&action.as_str()))
    };
    let scrolls = SCROLLS.contains(&role) && can(&["Scroll"]);
    let is_text = role == "statictext";
    let is_control = !handle.is_empty() && (can(&ACTS) || scrolls) && !is_text;
    let is_told = is_text && (label.is_empty() || label == inside.above);
    let is_shown = is_control || (!label.is_empty() && !is_told) || text("value").is_some();
    if is_shown {
        nodes.push(Node {
            role: role.to_owned(),
            label: label.to_owned(),
            value: tree["value"].as_str().map(str::to_owned),
            id: tree["native_id"]["value"].as_str().map(str::to_owned),
            states,
            part: inside.part.to_owned(),
            depth: inside.depth,
            is_control,
            is_offscreen,
            path: inside.path.clone(),
            handle: handle.to_owned(),
            ..Node::default()
        });
    }
    let path = match label.is_empty() {
        true => inside.path.clone(),
        false => format!("{}/{role} {label}", inside.path),
    };
    let inner = Inside {
        part: inside.part,
        path,
        above: if label.is_empty() {
            inside.above
        } else {
            label
        },
        depth: inside.depth + usize::from(is_shown),
        is_offscreen,
    };
    children(tree, &inner, nodes);
}

impl Backend for Desktop {
    fn program(&self) -> &Program {
        &self.program
    }

    fn has(&self, target: &Target) -> bool {
        target.is_desktop()
    }

    fn state(&self) -> Result<State, Failure> {
        let version = self.ask(&["version"])?;
        let version = version["version"].as_str().unwrap_or("unknown").to_owned();
        let permissions = self.ask(&["permissions"])?;
        let access = |name: &str, title: &str| {
            let state = permissions[name]["state"].as_str().unwrap_or("unknown");
            (title.to_owned(), state.replace('_', " "))
        };
        Ok(State {
            is_tested: self.program.is_tested(&version),
            version,
            access: vec![
                access("accessibility", "accessibility"),
                access("screen_recording", "screen recording"),
            ],
        })
    }

    fn targets(&self) -> Result<Vec<Target>, Failure> {
        let windows = self.ask(&["list-windows"])?;
        let windows = windows.as_array().into_iter().flatten();
        let is_question = |window: &&Value| {
            let title = window["title"].as_str().unwrap_or_default();
            let id = title.strip_prefix("aui ").unwrap_or_default();
            window["app_name"] == "osascript" && handoff::is_id(id)
        };
        let windows = windows.filter(|window| !is_question(window));
        let targets = windows.filter_map(|window| {
            Some(Target {
                id: format!("desktop:{}", window["id"].as_str()?),
                name: window["app_name"].as_str().unwrap_or("unknown").to_owned(),
                title: window["title"].as_str().unwrap_or_default().to_owned(),
            })
        });
        Ok(targets.collect())
    }

    fn read(&self, target: &Target) -> Result<Screen, Failure> {
        let window = target.own_id();
        let mut screen = Screen {
            title: target.title.clone(),
            is_complete: true,
            ..Screen::default()
        };
        self.part(&["--window-id", window], "", &mut screen)?;
        let surfaces = match self.ask(&["list-surfaces", "--window-id", window]) {
            Ok(surfaces) => surfaces,
            Err(error) => {
                let note = format!(
                    "open menus and dialogs could not be read: {}",
                    error.message
                );
                screen.notes.push(note);
                Value::Null
            }
        };
        for surface in surfaces["surfaces"].as_array().into_iter().flatten() {
            let kind = surface["type"].as_str().unwrap_or("window");
            let id = surface["id"].as_str().unwrap_or(window);
            if kind == "window" {
                if let (true, Some(title)) = (id == window, surface["title"].as_str()) {
                    title.clone_into(&mut screen.title);
                }
                continue;
            }
            let title = surface["title"].as_str().unwrap_or_default();
            let part = format!("{kind} {title}");
            let args = ["--window-id", id, "--surface", kind];
            let before = screen.nodes.len();
            if let Err(error) = self.part(&args, part.trim(), &mut screen) {
                let note = format!("an open {kind} could not be read: {}", error.message);
                screen.notes.push(note);
            }
            if is_repeated(&screen.nodes, before) {
                screen.nodes.truncate(before);
            }
        }
        screen.give_keys();
        Ok(screen)
    }

    fn act(
        &self,
        target: &Target,
        action: &Action,
        node: Option<&Node>,
        is_headed: bool,
    ) -> Result<Delivery, Failure> {
        let mut args = Vec::new();
        if is_headed {
            args.push("--headed");
        }
        let handle = node.map(|node| node.handle.as_str());
        let amount;
        let mut input = None;
        match action {
            Action::Click => args.push("click"),
            Action::Type { text, clear } => {
                args.push(if *clear { "set-value" } else { "type" });
                args.push("--stdin");
                input = Some(text.as_str());
            }
            Action::Key(key) => args.extend(["press", "--window-id", target.own_id(), key]),
            Action::Scroll {
                direction,
                amount: count,
            } => {
                if handle.is_none() {
                    let message = "on the desktop, 'aui scroll' needs to know what to scroll, as in 'aui scroll down e4'";
                    return Err(Failure::new(Code::Usage, message).next("aui view"));
                }
                amount = count.unwrap_or(3).to_string();
                args.extend([
                    "scroll",
                    "--direction",
                    direction.name(),
                    "--amount",
                    &amount,
                ]);
            }
        }
        args.extend(handle);
        self.do_it(&args, input)
    }

    fn picture(&self, target: &Target, path: &Path) -> Result<(), Failure> {
        let path = path.to_string_lossy();
        self.ask(&["screenshot", "--window-id", target.own_id(), &path])?;
        Ok(())
    }

    fn show_to_person(&self, target: &Target) -> Result<(), Failure> {
        self.ask(&["--headed", "focus-window", "--window-id", target.own_id()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn code(code: &str, delivery: &str, acts: bool) -> Code {
        let error = json!({"code": code, "message": "m", "disposition": {"delivery": delivery}});
        failure(&error, acts).code
    }

    #[test]
    fn every_error_has_a_meaning_of_its_own() {
        let not = "not_delivered";
        for known in [
            "STALE_REF",
            "SNAPSHOT_NOT_FOUND",
            "AMBIGUOUS_TARGET",
            "TREE_TOO_LARGE",
        ] {
            assert_eq!(code(known, not, true), Code::RefreshView);
        }
        assert_eq!(code("POLICY_DENIED", not, true), Code::NeedsHeaded);
        assert_eq!(code("PERM_DENIED", not, false), Code::GrantPermission);
        assert_eq!(code("WINDOW_NOT_FOUND", not, false), Code::ChooseTarget);
        assert_eq!(code("ACTION_NOT_SUPPORTED", not, true), Code::Unsupported);
        assert_eq!(code("TIMEOUT", not, true), Code::RefreshView);
        assert_eq!(code("TIMEOUT", "unknown", true), Code::Timeout);
        assert_eq!(code("TIMEOUT", "unknown", false), Code::Unavailable);
    }

    #[test]
    fn what_may_have_arrived_is_never_safe_to_repeat() {
        for known in [
            "ACTION_FAILED",
            "TEXT_DROPPED",
            "APP_UNRESPONSIVE",
            "INTERNAL",
            "NEW",
        ] {
            for delivery in ["unknown", "delivery_uncertain", "delivered_unverified", ""] {
                let code = code(known, delivery, true);
                assert_eq!(code.delivery().retry(), "unsafe", "{known} {delivery}");
            }
        }
    }

    #[test]
    fn a_window_that_has_to_be_in_front_needs_headed() {
        let error = json!({
            "code": "ACTION_FAILED", "message": "m",
            "details": {"check": "window_active"},
            "disposition": {"delivery": "not_delivered"}
        });
        assert_eq!(failure(&error, true).code, Code::NeedsHeaded);
    }
}
