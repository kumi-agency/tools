use std::path::Path;
use std::thread;
use std::time::Duration;

use serde_json::Value;

use super::program::{Call, State};
use super::{Action, Backend, Direction, Program, Target};
use crate::failure::{Code, Delivery, Failure};
use crate::screen::{Frame, Node, Screen};

const PROGRAM: Program = Program {
    name: "sim-use",
    variable: "AUI_SIM_USE",
    tested: "0.16.1",
    install: "brew install lycorp-jp/tap/sim-use",
};
const FIRST_READ: Duration = Duration::from_secs(150);
const KEYBOARD: Duration = Duration::from_millis(600);
const MENU: &str = "8";
const KEYS: [(&str, &str); 9] = [
    ("return", "40"),
    ("escape", "41"),
    ("delete", "42"),
    ("tab", "43"),
    ("space", "44"),
    ("right", "79"),
    ("left", "80"),
    ("down", "81"),
    ("up", "82"),
];

pub struct Device {
    program: Program,
}

impl Device {
    pub fn new() -> Self {
        Self { program: PROGRAM }
    }

    fn call(&self, mut call: Call) -> Result<Value, Failure> {
        if !has_utf8() {
            call.environment
                .push(("LC_ALL", Some("en_US.UTF-8".into())));
        }
        let answer = self.program.ask(&call)?;
        let json = answer.json();
        if let (Some(0), Some(mut json)) = (answer.code, json.clone())
            && json["ok"] == true
        {
            return Ok(json["data"].take());
        }
        let text = |name: &str| json.as_ref().and_then(|json| json[name].as_str());
        let mut message = text("error").map_or_else(|| answer.first_words(), str::to_owned);
        if let Some(hint) = text("hint") {
            message += &format!("; {hint}");
        }
        if message.is_empty() {
            "sim-use failed without a reason".clone_into(&mut message);
        }
        let code = match call.acts {
            true => Code::CheckEffect,
            false => Code::Unavailable,
        };
        let failure = Failure::new(code, message).with_answer(json.unwrap_or(Value::Null));
        Err(match call.acts {
            true => failure.next("aui view"),
            false => failure.next("aui status"),
        })
    }

    fn do_it(&self, target: &Target, args: &[&str], input: Option<&str>) -> Result<(), Failure> {
        let mut call = Call::new(args);
        let device = ["--device", target.own_id(), "--json"];
        call.args.extend(device.map(str::to_owned));
        call.input = input;
        call.acts = true;
        call.limit = Duration::from_secs(90);
        self.call(call)?;
        Ok(())
    }

    fn place_of(&self, target: &Target, node: &Node) -> Result<Place, Failure> {
        let now = self.read(target)?;
        let again = |message: String| Failure::new(Code::RefreshView, message).next("aui view");
        let mut found = now.nodes.iter().filter(|one| one.key == node.key);
        let (Some(one), None) = (found.next(), found.next()) else {
            let message = format!("{} is not there any more", node.text());
            return Err(again(message));
        };
        if one.states.iter().any(|state| state == "disabled") {
            return Err(again(format!("{} is disabled", node.text())));
        }
        let frame = one.frame.and_then(|frame| match now.size {
            Some(size) => frame.within(size),
            None => Some(frame),
        });
        let frame = frame.ok_or_else(|| {
            again(format!(
                "{} is outside of the screen; scroll to it",
                node.text()
            ))
        })?;
        Ok(Place {
            frame,
            is_switch: ["Switch", "Toggle"].contains(&one.role.as_str()),
            is_focused: one.states.iter().any(|state| state == "focused"),
        })
    }

    fn tap(&self, target: &Target, place: &Place) -> Result<(), Failure> {
        let (x, y) = place.frame.center();
        let point = format!("{x:.0},{y:.0}");
        let mut args = vec!["tap", "--point", &point];
        if place.is_switch && target.kind() == "ios" {
            args.extend(["--duration", "0.05"]);
        }
        self.do_it(target, &args, None)
    }

    fn write(
        &self,
        target: &Target,
        place: &Place,
        text: &str,
        clear: bool,
    ) -> Result<(), Failure> {
        let is_ios = target.kind() == "ios";
        let (x, y) = place.frame.center();
        let (x, y) = (format!("{x:.0}"), format!("{y:.0}"));
        let is_plain = text.chars().all(|c| (' '..='~').contains(&c));
        let mut args = match (is_ios, clear) {
            (false, false) => vec!["type"],
            (false, true) => vec!["android", "type", "--clear"],
            (true, false) if is_plain => vec!["type"],
            (true, false) => vec!["paste", "--menu-timeout", MENU],
            (true, true) => vec!["paste", "--replace", "--menu-timeout", MENU, "--via-menu"],
        };
        if is_ios && clear {
            args.extend(["--target-x", &x, "--target-y", &y]);
        } else if !place.is_focused {
            self.tap(target, place)?;
            thread::sleep(KEYBOARD);
        }
        args.push("--stdin");
        self.do_it(target, &args, Some(text))
    }

    fn key(&self, target: &Target, key: &str) -> Result<(), Failure> {
        let is_ios = target.kind() == "ios";
        let code = KEYS.iter().find(|(name, _)| *name == key);
        let buttons: &[&str] = match is_ios {
            true => &["home", "lock"],
            false => &["home", "back", "lock", "recents"],
        };
        match code {
            Some((_, code)) if is_ios => self.do_it(target, &["ios", "key", code], None),
            _ if buttons.contains(&key) => self.do_it(target, &["button", key], None),
            _ => {
                let mut known: Vec<&str> = buttons.to_vec();
                if is_ios {
                    known.extend(KEYS.map(|(name, _)| name));
                }
                let message = format!(
                    "'{key}' cannot be pressed on {}; only {} can",
                    target.kind(),
                    known.join(", ")
                );
                Err(Failure::new(Code::Unsupported, message))
            }
        }
    }

    fn swipe(&self, target: &Target, frame: Frame, direction: Direction) -> Result<(), Failure> {
        let (x, y) = frame.center();
        let (across, along) = (frame.width * 0.3, frame.height * 0.3);
        let (from, to) = match direction {
            Direction::Down => ((x, y + along), (x, y - along)),
            Direction::Up => ((x, y - along), (x, y + along)),
            Direction::Right => ((x + across, y), (x - across, y)),
            Direction::Left => ((x - across, y), (x + across, y)),
        };
        let point = |(x, y): (f64, f64)| format!("{x:.0},{y:.0}");
        self.do_it(
            target,
            &["swipe", "--from", &point(from), "--to", &point(to)],
            None,
        )
    }
}

fn has_utf8() -> bool {
    let names = ["LC_ALL", "LC_CTYPE", "LANG"];
    let values = names.into_iter().filter_map(std::env::var_os);
    let mut values = values.filter(|value| !value.is_empty());
    values.next().is_some_and(|value| {
        let value = value.to_string_lossy().to_lowercase();
        value.contains("utf-8") || value.contains("utf8")
    })
}

struct Place {
    frame: Frame,
    is_switch: bool,
    is_focused: bool,
}

fn frame(value: &Value) -> Option<Frame> {
    Some(Frame {
        x: value["x"].as_f64()?,
        y: value["y"].as_f64()?,
        width: value["width"].as_f64()?,
        height: value["height"].as_f64()?,
    })
}

fn screen(data: &Value) -> Option<Screen> {
    let entries = data["entries"].as_array()?;
    let mut nodes: Vec<Node> = Vec::new();
    for entry in entries {
        let text = |name: &str| {
            let text = entry[name].as_str().map(str::trim);
            text.filter(|text| !text.is_empty())
        };
        let role = text("role").unwrap_or("Element");
        let is_field = ["Field", "TextArea", "TextView", "EditText"]
            .iter()
            .any(|name| role.contains(name));
        let (said, hint) = (text("label"), text("hint"));
        let mut value = entry["value"].as_str();
        let label = match (is_field, said, hint) {
            (true, said, Some(hint)) => {
                value = value.or(said).filter(|value| *value != hint);
                hint
            }
            (true, Some(said), None) if value == Some(said) => "",
            _ => said.or(hint).unwrap_or_default(),
        };
        let states = entry["states"].as_array().into_iter().flatten();
        let states = states.filter_map(Value::as_str);
        let states = states.filter(|state| !state.starts_with("value="));
        nodes.push(Node {
            role: role.to_owned(),
            label: label.to_owned(),
            value: value.map(str::to_owned),
            id: text("uniqueId").or(text("resource_id")).map(str::to_owned),
            states: states.map(str::to_owned).collect(),
            part: text_of_region(&entry["region"]),
            frame: frame(&entry["frame"]),
            is_control: true,
            path: data["appPackage"].as_str().unwrap_or_default().to_owned(),
            ..Node::default()
        });
    }
    let text = |name: &str| data[name].as_str().unwrap_or_default().to_owned();
    let mut screen = Screen {
        app: text("appLabel"),
        title: text("appPackage"),
        nodes,
        is_complete: true,
        size: frame(&data["screen"]),
        notes: Vec::new(),
    };
    if data["crashDialog"].is_object() {
        let note = "the system says that an app has crashed; tell the person, do not go on";
        screen.notes.push(note.to_owned());
    }
    screen.give_keys();
    Some(screen)
}

fn text_of_region(region: &Value) -> String {
    let kind = region["kind"].as_str().unwrap_or_default();
    match region["label"].as_str() {
        Some(label) if !label.is_empty() => format!("{kind} {label}"),
        _ => kind.to_owned(),
    }
}

impl Backend for Device {
    fn program(&self) -> &Program {
        &self.program
    }

    fn has(&self, target: &Target) -> bool {
        ["ios", "android"].contains(&target.kind())
    }

    fn state(&self) -> Result<State, Failure> {
        let answer = self.program.ask(&Call::new(&["--version"]))?;
        let version = answer.out.trim().trim_start_matches('v').to_owned();
        if answer.code != Some(0) || version.is_empty() {
            return Err(Failure::new(Code::Unavailable, answer.first_words()));
        }
        Ok(State {
            is_tested: self.program.is_tested(&version),
            version,
            access: Vec::new(),
        })
    }

    fn targets(&self) -> Result<Vec<Target>, Failure> {
        let args: &[&str] = match cfg!(target_os = "macos") {
            true => &["devices", "--json", "--no-physical-ios"],
            false => &["devices", "--json"],
        };
        let data = self.call(Call::new(args))?;
        let devices = data["devices"].as_array().into_iter().flatten();
        let targets = devices.filter_map(|device| {
            let platform = device["platform"].as_str()?;
            let id = device["deviceId"].as_str().or(device["udid"].as_str())?;
            let is_real_ios = platform == "ios" && device["kind"] == "physical";
            let is_ready = ["Booted", "device"].contains(&device["state"].as_str()?);
            (is_ready && !is_real_ios).then(|| Target {
                id: format!("{platform}:{id}"),
                name: device["name"].as_str().unwrap_or("unknown").to_owned(),
                title: device["runtime"].as_str().unwrap_or_default().to_owned(),
            })
        });
        Ok(targets.collect())
    }

    fn read(&self, target: &Target) -> Result<Screen, Failure> {
        let args = ["ui", "--json", "--no-raw", "--device", target.own_id()];
        let data = self.call(Call {
            limit: FIRST_READ,
            ..Call::new(&args)
        })?;
        screen(&data).ok_or_else(|| {
            let message = "sim-use gave no list of what is on the screen";
            Failure::new(Code::Unavailable, message)
        })
    }

    fn act(
        &self,
        target: &Target,
        action: &Action,
        node: Option<&Node>,
        _: bool,
    ) -> Result<Delivery, Failure> {
        let place = node.map(|node| self.place_of(target, node)).transpose()?;
        match (action, place) {
            (Action::Click, Some(place)) => self.tap(target, &place)?,
            (Action::Type { text, clear }, Some(place)) => {
                self.write(target, &place, text, *clear)
                    .map_err(|failure| match failure.code {
                        Code::Timeout => failure,
                        _ => Failure {
                            code: Code::CheckEffect,
                            ..failure
                        },
                    })?;
            }
            (Action::Key(key), _) => self.key(target, key)?,
            (Action::Scroll { direction, amount }, place) => {
                let frame = match place {
                    Some(place) => place.frame,
                    None => self.read(target)?.size.ok_or_else(|| {
                        let message = "sim-use did not say how large the screen is";
                        Failure::new(Code::Unavailable, message)
                    })?,
                };
                for _ in 0..amount.unwrap_or(1) {
                    self.swipe(target, frame, *direction)?;
                }
            }
            (Action::Click | Action::Type { .. }, None) => {
                let message = "say which control, as in e4";
                return Err(Failure::new(Code::Usage, message).next("aui view"));
            }
        }
        Ok(Delivery::Unverified)
    }

    fn picture(&self, target: &Target, path: &Path) -> Result<(), Failure> {
        let path = path.to_string_lossy();
        let args = ["screenshot", "--output", &path, "--json"];
        let mut call = Call::new(&args);
        call.args
            .extend(["--device", target.own_id()].map(str::to_owned));
        self.call(call)?;
        Ok(())
    }

    fn show_to_person(&self, _: &Target) -> Result<(), Failure> {
        Ok(())
    }
}
