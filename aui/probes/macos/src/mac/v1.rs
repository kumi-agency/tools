use super::ax;
use super::capture::{self, Shareable, Size};
use super::env::{pump, wait_until, windows, Win};
use super::fixture::Fx;
use crate::ipc;
use crate::out::{say, Run};
use crate::pixels::{analyse, Expect};
use serde_json::{json, Map, Value};

const KINDS: [(&str, &str); 6] = [
    ("childwindow", "普通子窗口"),
    ("sheet", "sheet"),
    ("popover", "popover"),
    ("menu", "右键菜单"),
    ("filesheet", "文件选择框（附在窗口上）"),
    ("filepanel", "文件选择框（独立窗口）"),
];

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    let (r, t) = (
        (a[0] + a[2]).max(b[0] + b[2]),
        (a[1] + a[3]).max(b[1] + b[3]),
    );
    [x, y, r - x, t - y]
}

fn summarise(s: &capture::Shot, e: &Expect, fx: &Fx) -> Value {
    let mut v = json!({"info": s.info});
    if let Some(f) = &s.frame {
        let mut a = analyse(f, e);
        if let Some(t) = a["tick"].as_i64() {
            let now = ipc::f(&fx.state(), "tick") as i64;
            a["age_ticks"] = json!((now - t).rem_euclid(256));
        }
        v["seen"] = a;
    }
    v
}

fn captures(fx: &Fx, sc: &Shareable, e: &Expect, children: &[Win]) -> Map<String, Value> {
    let mut m = Map::new();
    let Some(w) = sc.window(fx.main_id()) else {
        m.insert("main_window_shareable".into(), json!(false));
        return m;
    };
    m.insert("main_window_shareable".into(), json!(true));
    let mut put = |k: &str, s: capture::Shot| {
        m.insert(k.into(), summarise(&s, e, fx));
    };
    put("shot_off", capture::shot(w, false, Size::Content));
    put("stream_off", capture::stream(w, false, Size::Content, 0.8));
    if !children.is_empty() {
        put("shot_on", capture::shot(w, true, Size::Content));
        put("stream_on", capture::stream(w, true, Size::Content, 0.8));
        if let Some(win) = e.window {
            let u = children.iter().fold(win, |u, c| union(u, c.frame));
            let size = Size::Points(u[2], u[3]);
            put("stream_on_union", capture::stream(w, true, size, 0.8));
        }
        for (i, c) in children.iter().take(3).enumerate() {
            if let Some(cw) = sc.window(c.id) {
                let own = Expect {
                    window: Some(c.frame),
                    a: None,
                    b: None,
                    ..*e
                };
                let s = capture::stream(cw, false, Size::Content, 0.8);
                m.insert(format!("child_alone_{i}"), summarise(&s, &own, fx));
            } else {
                m.insert(format!("child_alone_{i}"), json!({"shareable": false}));
            }
        }
    }
    m
}

fn vis(m: &Map<String, Value>, k: &str) -> f64 {
    m.get(k)
        .map(|v| v["seen"]["child_visible"].as_f64().unwrap_or(0.0))
        .unwrap_or(0.0)
}
fn pct(x: f64) -> String {
    if x > 0.02 {
        format!("{:.0}%", x * 100.0)
    } else {
        "看不到".into()
    }
}

pub fn popups(run: &Run, fx: &Fx) {
    if !fx.to_front() {
        say("⚠️  没能把测试窗口带到前面，右键菜单可能打不开，其余照常。");
    }
    for (kind, label) in KINDS {
        let id = format!("v1.{}.{kind}", fx.name);
        if !fx.supports(kind) {
            continue;
        }
        let before: Vec<u32> = windows().iter().map(|w| w.id).collect();
        fx.tell("open", kind);
        if !wait_until(6.0, || !fx.state()["marks"]["child"].is_null()) {
            run.case(
                &id,
                "skip",
                json!({"reason": "did not open"}),
                &format!("{label}：没有打开"),
            );
            fx.tell("close", "");
            continue;
        }
        pump(1.0);
        let e = fx.expect();
        let children: Vec<Win> = windows()
            .into_iter()
            .filter(|w| {
                !before.contains(&w.id)
                    && w.onscreen
                    && w.frame[2] > 20.0
                    && w.frame[3] > 20.0
                    && (w.pid == fx.pid || w.open_panel_service)
            })
            .collect();
        let sc = match capture::shareable() {
            Ok(s) => s,
            Err(err) => {
                run.case(
                    &id,
                    "fail",
                    json!({"error": err}),
                    &format!("{label}：拿不到窗口列表（{err}）"),
                );
                fx.tell("close", "");
                return;
            }
        };
        let m = captures(fx, &sc, &e, &children);

        let listed = fx.find("probe-mark-child");
        let hit = e.child.map(|c| {
            fx.app
                .at(c[0] + c[2] / 2.0, c[1] + c[3] / 2.0)
                .map(|el| (el.is_called("probe-mark-child"), el.role()))
        });
        let ax = json!({
            "listed": listed.is_some(),
            "path": listed.as_ref().map(|l| l.1.clone()),
            "rect": listed.as_ref().and_then(|l| l.0.rect()),
            "true_rect": e.child,
            "native_button_listed": fx.find("probe-native-child").is_some(),
            "hit_test": match hit {
                Some(Ok((same, role))) => json!({"same": same, "role": role}),
                Some(Err(c)) => json!({"error": ax::err_name(c)}),
                None => Value::Null,
            },
        });
        let (off, on, alone) = (
            vis(&m, "stream_off"),
            vis(&m, "stream_on"),
            (0..3)
                .map(|i| vis(&m, &format!("child_alone_{i}")))
                .fold(0.0, f64::max),
        );
        let on_scale = m
            .get("stream_on")
            .and_then(|v| v["seen"]["measured_scale"].as_f64());
        let kept = on_scale.map(|s| (s - e.nominal_scale).abs() < 0.02);
        let plan1 = on > 0.9 && kept == Some(true);
        let plan2 = alone > 0.9;
        let text = format!(
            "{label}：开关关 {}，开关开 {}（主画面{}），单独拍 {}；控件树{}",
            pct(off),
            pct(on),
            match kept {
                Some(true) => "尺寸不变".to_string(),
                Some(false) => format!("被缩放到 {:.2}x", on_scale.unwrap_or(0.0)),
                None => "看不全，尺寸无法判断".to_string(),
            },
            pct(alone),
            if listed.is_some() { "有" } else { "没有" },
        );
        run.case(
            &id,
            if plan1 || plan2 { "ok" } else { "fail" },
            json!({
                "plan1_single_stream": plan1, "plan2_composite": plan2,
                "main": e.window, "nominal_scale": e.nominal_scale,
                "new_windows": children.iter().map(|c| json!({
                    "id": c.id, "layer": c.layer, "frame": c.frame, "own_process": c.pid == fx.pid,
                })).collect::<Vec<_>>(),
                "sck_windows": sc.of_pid(fx.pid),
                "captures": m, "ax": ax,
            }),
            &text,
        );
        fx.tell("close", "");
        wait_until(4.0, || fx.state()["marks"]["child"].is_null());
        pump(0.6);
    }
}

fn one_state(run: &Run, fx: &Fx, state: &str, label: &str) {
    let e = fx.expect();
    let id = format!("v1.{}.state.{state}", fx.name);
    let main = fx.main_id();
    let onscreen = windows().iter().any(|w| w.id == main && w.onscreen);
    let m = match capture::shareable() {
        Ok(sc) => captures(fx, &sc, &e, &[]),
        Err(err) => Map::from_iter([("error".to_string(), json!(err))]),
    };
    let listed = fx.find("probe-mark-a").is_some();
    let desc = |k: &str| -> (bool, String) {
        let seen = m.get(k).map(|v| v["seen"].clone()).unwrap_or(Value::Null);
        if seen["mark_a"] != json!(true) {
            return (false, "没有画面".into());
        }
        match seen["age_ticks"].as_i64() {
            Some(t) if t <= 5 => (true, "实时".into()),
            Some(t) => (false, format!("旧画面（约 {:.1} 秒前）", t as f64 / 10.0)),
            None => (true, "有画面".into()),
        }
    };
    let ((live_shot, shot), (live_stream, stream)) = (desc("shot_off"), desc("stream_off"));
    let verdict = match (live_shot, live_stream) {
        (true, true) => "ok",
        (false, false) => "fail",
        _ => "partial",
    };
    run.case(
        &id,
        verdict,
        json!({"onscreen": onscreen, "captures": m, "ax_listed": listed}),
        &format!(
            "{label}：截图{shot}，视频流{stream}；控件树{}",
            if listed { "可读" } else { "读不到" }
        ),
    );
}

pub fn states(run: &Run, fx: &Fx, other_space: bool) {
    one_state(run, fx, "normal", "正常显示");
    for (op, label) in [
        ("cover", "被完全挡住"),
        ("minimize", "最小化"),
        ("hide", "应用被隐藏"),
    ] {
        if !fx.supports(op) {
            continue;
        }
        fx.tell("state", op);
        pump(2.0);
        one_state(run, fx, op, label);
        fx.tell("state", "restore");
        pump(1.5);
    }
    if other_space {
        let main = fx.main_id();
        say("👉 请在 60 秒内切到另一个桌面空间（Ctrl+→，或触控板三指左滑）。听到提示音前先别切回来。");
        let gone = wait_until(60.0, || {
            !windows().iter().any(|w| w.id == main && w.onscreen)
        });
        if gone {
            pump(2.0);
            one_state(run, fx, "other_space", "在另一个桌面空间");
            let back = windows().iter().any(|w| w.id == main && w.onscreen);
            run.case(
                &format!("v1.{}.state.other_space.valid", fx.name),
                if back { "fail" } else { "info" },
                json!({"returned_early": back}),
                if back {
                    "切回得太早，这一项请重测"
                } else {
                    "测完了，可以切回来了"
                },
            );
        } else {
            run.case(
                &format!("v1.{}.state.other_space", fx.name),
                "skip",
                json!({"reason": "window stayed on screen"}),
                "没有检测到切换桌面空间，已跳过",
            );
        }
        beep();
    }
}

pub fn beep() {
    let _ = std::process::Command::new("/usr/bin/afplay")
        .arg("/System/Library/Sounds/Glass.aiff")
        .status();
}
