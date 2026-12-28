#![allow(dead_code)]
use crate::ipc;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Write;
use std::sync::Mutex;

static LOG: Mutex<Option<File>> = Mutex::new(None);

pub fn log_to(path: &str) {
    *LOG.lock().unwrap() = File::create(path).ok();
}
pub fn say(line: &str) {
    println!("{line}");
    if let Some(f) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

pub struct Run {
    pub head: Value,
}
impl Run {
    pub fn case(&self, id: &str, verdict: &str, data: Value, text: &str) {
        let mark = match verdict {
            "ok" => "✅",
            "partial" => "⚠️ ",
            "fail" => "❌",
            "skip" => "⏭ ",
            _ => "ℹ️ ",
        };
        say(&format!("{mark} {id}  {text}"));
        let line = json!({"run": self.head, "case": id, "verdict": verdict, "data": data});
        if let Err(e) = ipc::append_result(&line) {
            say(&format!("   结果写入失败：{e}"));
        }
    }
}
