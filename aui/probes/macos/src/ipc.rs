#![allow(dead_code)]
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub fn base() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME")).join("aui-probe-results")
}
pub fn results_file() -> PathBuf {
    base().join("results.jsonl")
}
pub fn dir(fixture: &str) -> PathBuf {
    base().join("ipc").join(fixture)
}

pub fn write_atomic(path: &PathBuf, v: &Value) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, v.to_string())?;
    fs::rename(&tmp, path)
}
pub fn read_json(path: &PathBuf) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

pub fn state(fixture: &str) -> Option<Value> {
    read_json(&dir(fixture).join("state.json"))
}
pub fn live_state(fixture: &str) -> Option<Value> {
    let meta = fs::metadata(dir(fixture).join("state.json")).ok()?;
    let age = SystemTime::now()
        .duration_since(meta.modified().ok()?)
        .unwrap_or_default();
    if age < Duration::from_secs(2) {
        state(fixture)
    } else {
        None
    }
}

pub fn post(fixture: &str, op: &str, arg: &str) -> std::io::Result<i64> {
    let id = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as i64;
    write_atomic(
        &dir(fixture).join("cmd.json"),
        &json!({"id": id, "op": op, "arg": arg}),
    )?;
    Ok(id)
}

pub fn append_result(v: &Value) -> std::io::Result<()> {
    fs::create_dir_all(base())?;
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(results_file())?;
    f.write_all(format!("{v}\n").as_bytes())
}

pub fn f(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}
pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
pub fn rect(v: &Value) -> Option<[f64; 4]> {
    let a = v.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut r = [0.0; 4];
    for (i, x) in a.iter().enumerate() {
        r[i] = x.as_f64()?;
    }
    Some(r)
}
