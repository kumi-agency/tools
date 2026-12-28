use super::ax::{self, El};
use super::env::{pump, wait_until};
use crate::ipc;
use crate::out::say;
use crate::pixels::Expect;
use serde_json::Value;

pub struct Fx {
    pub name: String,
    pub bundle: String,
    pub pid: i32,
    pub app: El,
}

pub fn attach(name: &str) -> Option<Fx> {
    let mut st = None;
    wait_until(3.0, || {
        st = ipc::live_state(name);
        st.is_some()
    });
    let Some(st) = st else {
        say(&format!("❌ 测试窗口 {name} 没有运行，跳过。"));
        return None;
    };
    let pid = ipc::f(&st, "pid") as i32;
    Some(Fx {
        name: name.into(),
        bundle: ipc::s(&st, "bundle").into(),
        pid,
        app: El::app(pid),
    })
}

impl Fx {
    pub fn state(&self) -> Value {
        ipc::live_state(&self.name).unwrap_or(Value::Null)
    }
    pub fn model(&self) -> Value {
        self.state()["model"].clone()
    }
    pub fn tell(&self, op: &str, arg: &str) -> bool {
        let Ok(id) = ipc::post(&self.name, op, arg) else {
            return false;
        };
        wait_until(5.0, || self.state()["ack"].as_i64() == Some(id))
    }
    pub fn supports(&self, what: &str) -> bool {
        self.state()["kinds"]
            .as_array()
            .is_some_and(|a| a.iter().any(|k| k == what))
    }
    pub fn main_id(&self) -> u32 {
        ipc::f(&self.state()["main"], "id") as u32
    }
    pub fn control(&self, name: &str) -> Option<[f64; 4]> {
        ipc::rect(&self.state()["controls"][name])
    }
    pub fn expect(&self) -> Expect {
        let st = self.state();
        Expect {
            window: ipc::rect(&st["main"]["frame"]),
            a: ipc::rect(&st["marks"]["a"]),
            b: ipc::rect(&st["marks"]["b"]),
            child: ipc::rect(&st["marks"]["child"]),
            nominal_scale: st["main"]["scale"].as_f64().unwrap_or(2.0),
        }
    }
    pub fn to_front(&self) -> bool {
        self.tell("activate", "");
        if self.name != "electron" {
            let _ = std::process::Command::new("/usr/bin/open")
                .args(["-b", &self.bundle])
                .status();
        }
        wait_until(4.0, || super::env::frontmost() == self.pid)
    }
    pub fn must_be_background(&self) -> bool {
        if super::env::frontmost() != self.pid {
            return true;
        }
        say("👉 请点一下终端窗口，让测试窗口退到后台（20 秒内）。");
        wait_until(20.0, || super::env::frontmost() != self.pid)
    }
    pub fn wake_web_tree(&self) -> Result<(), i32> {
        let r = self.app.set_bool("AXManualAccessibility", true);
        pump(1.5);
        r
    }
    pub fn find(&self, id: &str) -> Option<(El, String)> {
        ax::find(&self.app, id)
    }
}
