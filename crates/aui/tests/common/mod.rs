#![allow(dead_code)]

use std::fs;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static COUNT: AtomicUsize = AtomicUsize::new(0);

pub struct Place {
    pub folder: PathBuf,
}

pub struct Said {
    pub code: i32,
    pub out: String,
    pub error: String,
}

impl Said {
    fn new(output: &Output) -> Self {
        Self {
            code: output.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            error: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|_| panic!("no JSON: {}{}", self.out, self.error))
    }

    #[track_caller]
    pub fn is(self, code: i32) -> Self {
        assert_eq!(self.code, code, "{}{}", self.out, self.error);
        self
    }

    #[track_caller]
    pub fn has(self, text: &str) -> Self {
        let all = format!("{}{}", self.out, self.error);
        assert!(all.contains(text), "no '{text}' in:\n{all}");
        self
    }

    #[track_caller]
    pub fn lacks(self, text: &str) -> Self {
        let all = format!("{}{}", self.out, self.error);
        assert!(!all.contains(text), "'{text}' is in:\n{all}");
        self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Place {
    pub fn empty() -> Self {
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("aui-test-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self { folder }
    }

    pub fn new() -> Self {
        let place = Self::empty();
        for name in ["agent-desktop", "sim-use"] {
            let path = place.folder.join(name);
            fs::write(&path, include_str!("fake.sh")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        place.desktop("version", 1, json!({"version": "1.4.1"}));
        let granted = json!({"state": "granted"});
        place.desktop(
            "permissions",
            1,
            json!({"accessibility": granted, "screen_recording": granted}),
        );
        place.desktop(
            "list-windows",
            1,
            json!([
                {"id": "w-1", "app_name": "Notes", "title": "All notes"},
                {"id": "w-2", "app_name": "Mail", "title": "Inbox"},
                {"id": "w-3", "app_name": "Mail", "title": "Draft"}
            ]),
        );
        place.desktop("list-surfaces", 1, json!({"surfaces": []}));
        place.answer("sim-use", "version", 1, "0.16.1\n");
        place.device(
            "devices",
            1,
            json!({"devices": [
                {"deviceId": "AAAA-BBBB", "name": "iPhone 17 Pro", "platform": "ios", "kind": "simulator", "state": "Booted", "runtime": "iOS 27.0"},
                {"deviceId": "emulator-5554", "name": "Medium_Phone", "platform": "android", "kind": "emulator", "state": "device", "runtime": "Android"},
                {"deviceId": "0000-1111", "name": "My iPhone", "platform": "ios", "kind": "physical", "state": "Booted", "runtime": "iOS 27.0"}
            ]}),
        );
        place
    }

    pub fn answer(&self, program: &str, command: &str, number: u32, text: &str) {
        let name = format!("{program}-{command}.{number}");
        fs::write(self.folder.join(name), text).unwrap();
    }

    pub fn desktop(&self, command: &str, number: u32, data: Value) {
        let all = json!({"version": "2.7", "ok": true, "command": command, "data": data});
        self.answer("agent-desktop", command, number, &all.to_string());
    }

    pub fn desktop_fails(&self, command: &str, number: u32, code: &str, delivery: &str) {
        let error = json!({"code": code, "message": format!("about {code}"), "disposition": {"delivery": delivery}});
        let all = json!({"version": "2.7", "ok": false, "command": command, "error": error});
        self.answer("agent-desktop", command, number, &all.to_string());
    }

    pub fn device(&self, command: &str, number: u32, data: Value) {
        let all = json!({"data": data, "ok": true});
        self.answer("sim-use", command, number, &all.to_string());
    }

    pub fn device_fails(&self, command: &str, number: u32, error: &str, hint: &str) {
        let all = json!({"error": error, "hint": hint, "ok": false});
        self.answer("sim-use", command, number, &all.to_string());
    }

    pub fn start_again(&self, program: &str, command: &str) {
        let _ = fs::remove_file(self.folder.join(format!("{program}-{command}.count")));
    }

    pub fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.folder.join("calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }

    pub fn calls_of(&self, start: &str) -> Vec<String> {
        let mut calls = self.calls();
        calls.retain(|call| call.starts_with(start));
        calls
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aui"));
        command
            .args(args)
            .current_dir(&self.folder)
            .env("PATH", "/usr/bin:/bin")
            .env("AUI_STATE_DIR", self.folder.join("state"))
            .env("AUI_AGENT_DESKTOP", self.folder.join("agent-desktop"))
            .env("AUI_SIM_USE", self.folder.join("sim-use"))
            .env("AUI_NO_DIALOG", "1")
            .env("ASH_SESSION", "test")
            .stdin(Stdio::null());
        command
    }

    pub fn aui(&self, args: &[&str]) -> Said {
        Said::new(&self.command(args).output().unwrap())
    }

    pub fn person(&self, args: &[&str]) -> Said {
        let (mut first, mut second) = (0, 0);
        let opened =
            unsafe { libc::openpty(&mut first, &mut second, null_mut(), null_mut(), null_mut()) };
        assert_eq!(opened, 0);
        let (_first, second) =
            unsafe { (OwnedFd::from_raw_fd(first), OwnedFd::from_raw_fd(second)) };
        let mut command = self.command(args);
        Said::new(&command.stdin(Stdio::from(second)).output().unwrap())
    }
}

pub fn window(snapshot: &str, children: Value) -> Value {
    let children = with_refs(snapshot, children);
    json!({
        "app": "Notes", "complete": true, "snapshot_id": snapshot,
        "tree": {"role": "window", "name": "All notes", "children": children}
    })
}

fn with_refs(snapshot: &str, mut children: Value) -> Value {
    for child in children.as_array_mut().unwrap() {
        if let Some(number) = child["ref_id"].as_u64() {
            child["ref_id"] = json!(format!("@{snapshot}:e{number}"));
        }
        if child["children"].is_array() {
            child["children"] = with_refs(snapshot, child["children"].take());
        }
    }
    children
}

pub fn button(number: u32, name: &str) -> Value {
    json!({"role": "button", "name": name, "ref_id": number, "available_actions": ["Click", "SetFocus"]})
}

pub fn field(number: u32, name: &str, value: &str) -> Value {
    json!({
        "role": "textfield", "name": name, "value": value, "ref_id": number,
        "available_actions": ["SetValue", "TypeText", "SetFocus"]
    })
}

pub fn text(name: &str) -> Value {
    json!({"role": "statictext", "name": name})
}

pub fn phone(entries: Value) -> Value {
    json!({
        "platform": "ios", "outline": "", "lists": [], "appLabel": "Shop", "appPackage": "com.example.shop",
        "screen": {"x": 0, "y": 0, "width": 400, "height": 800}, "entries": entries
    })
}

pub fn entry(at: u32, role: &str, label: &str, frame: [i32; 4]) -> Value {
    json!({
        "aliases": {"at": at}, "role": role, "label": label, "states": [], "region": {"kind": "content"},
        "frame": {"x": frame[0], "y": frame[1], "width": frame[2], "height": frame[3]}
    })
}
