use super::ax;
use super::capture::{self, Size};
use super::env::{self, pump, wait_until};
use super::fixture::Fx;
use super::v1::beep;
use crate::out::{say, Run};
use crate::pixels::{find as find_mark, Mark};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventTapLocation, CGEventType, CGMouseButton, CGScrollEventUnit,
    CGWarpMouseCursorPosition,
};
use serde_json::{json, Value};
use std::time::Instant;

struct Tally<'a> {
    run: &'a Run,
    fx: &'a Fx,
    prefix: &'a str,
    asked: Value,
}
impl Tally<'_> {
    fn put(&self, op: &str, ok: bool, mut data: Value, text: &str) {
        data["per_app_trust"] = self.asked.clone();
        self.run.case(
            &format!("{}.{}.{op}", self.prefix, self.fx.name),
            if ok { "ok" } else { "fail" },
            data,
            text,
        );
    }
}

pub fn report_access(run: &Run, prefix: &str, fxs: &[Fx]) {
    let pairs: Vec<(&str, &str)> = fxs
        .iter()
        .map(|f| (f.name.as_str(), f.bundle.as_str()))
        .collect();
    let a = env::access(&pairs);
    let yes = |v: &Value| match v.as_bool() {
        Some(true) => "是",
        Some(false) => "否",
        None => "系统没有这个查询",
    };
    let mut t = format!(
        "系统说：总授权 {}，可发键鼠事件 {}，可录屏 {}",
        yes(&a["ax_trusted"]),
        yes(&a["post_events"]),
        yes(&a["screen_capture"])
    );
    for f in fxs {
        t += &format!(
            "；对 {} 的授权 {}",
            f.name,
            yes(&a["ax_trusted_for"][&f.name])
        );
    }
    run.case(&format!("{prefix}.access"), "info", a, &t);
}

pub fn operations(run: &Run, prefix: &str, fx: &Fx, ask: bool, events: bool) {
    let t = Tally {
        run,
        fx,
        prefix,
        asked: json!(env::trusted_for(&fx.bundle)),
    };
    if ask {
        say(&format!(
            "👉 正在接触 {}。如果系统弹出询问，请点允许（30 秒内）。",
            fx.name
        ));
    }
    let mut tries = vec![];
    let begin = Instant::now();
    let reached = wait_until(if ask { 30.0 } else { 0.0 }, || {
        let at = Instant::now();
        let r = fx.app.attr("AXWindows");
        if tries.len() < 40 {
            tries.push(json!({
                "at_ms": begin.elapsed().as_millis() as u64,
                "took_ms": at.elapsed().as_millis() as u64,
                "result": ax::err_name(r.as_ref().err().copied().unwrap_or(0)),
            }));
        }
        if r.is_err() && ask {
            pump(0.7);
        }
        r.is_ok()
    });
    let first = tries
        .last()
        .map(|v| v["result"].clone())
        .unwrap_or_default();
    t.put(
        "first_contact",
        reached,
        json!({"tries": tries}),
        &format!("首次接触 {}：{}", fx.name, first.as_str().unwrap_or("")),
    );

    let web = if fx.name == "electron" {
        Some(
            fx.wake_web_tree()
                .err()
                .map_or("success".to_string(), ax::err_name),
        )
    } else {
        None
    };
    let mut pids = vec![];
    let n = ax::walk(&fx.app, 6000, &mut |e, _| {
        if let Some(p) = e.pid() {
            if !pids.contains(&p) {
                pids.push(p);
            }
        }
        true
    });
    let btn = fx.find("probe-button");
    t.put(
        "view",
        btn.is_some(),
        json!({
            "nodes": n, "processes_in_tree": pids.len(), "manual_accessibility": web,
            "helpers": helper_trust(fx),
        }),
        &format!(
            "读控件树：{n} 个节点，按钮{}",
            if btn.is_some() { "找到" } else { "没找到" }
        ),
    );

    let before = fx.model()["button_count"].as_i64().unwrap_or(0);
    let r = btn.as_ref().map(|b| b.0.perform("AXPress"));
    let changed = wait_until(1.5, || {
        fx.model()["button_count"].as_i64().unwrap_or(0) > before
    });
    t.put(
        "ax_click",
        changed,
        json!({"returned": code(&r), "app_data_changed": changed}),
        &format!("无障碍点击：返回 {}，应用数据{}", code(&r), moved(changed)),
    );

    let want = format!("v2-{}", std::process::id());
    let field = fx.find("probe-field");
    let r = field.as_ref().map(|f| f.0.set_text("AXValue", &want));
    let raw = wait_until(1.0, || fx.model()["field_raw"] == json!(want));
    t.put(
        "ax_set_value",
        raw,
        json!({"returned": code(&r), "control_shows_it": raw}),
        &format!("无障碍设值：返回 {}，控件内容{}", code(&r), moved(raw)),
    );

    let (r, how, ok) = scroll(fx);
    t.put(
        "ax_scroll",
        ok,
        json!({"returned": r, "method": how, "position_changed": ok}),
        &format!("无障碍滚动（{how}）：返回 {r}，位置{}", moved(ok)),
    );

    let seen = capture::shareable().map(|sc| {
        sc.window(fx.main_id()).map(|w| {
            let s = capture::shot(w, false, Size::Content);
            (
                s.frame
                    .as_ref()
                    .is_some_and(|f| find_mark(f, Mark::A).is_some()),
                s.info,
            )
        })
    });
    let (ok, data) = match seen {
        Ok(Some((ok, info))) => (ok, json!({"info": info})),
        Ok(None) => (false, json!({"error": "window not shareable"})),
        Err(e) => (false, json!({"error": e})),
    };
    t.put(
        "screenshot",
        ok,
        data,
        if ok {
            "截图：正常"
        } else {
            "截图：拿不到画面"
        },
    );

    if events {
        physical(&t);
    }
}

fn code(r: &Option<Result<(), i32>>) -> String {
    match r {
        None => "没找到控件".into(),
        Some(Ok(())) => "成功".into(),
        Some(Err(c)) => ax::err_name(*c),
    }
}
fn moved(b: bool) -> &'static str {
    if b {
        "变了"
    } else {
        "没变"
    }
}

pub fn scroll(fx: &Fx) -> (String, &'static str, bool) {
    let before = fx.model()["scroll"].as_f64().unwrap_or(0.0);
    let moved = |fx: &Fx| {
        wait_until(1.0, || {
            (fx.model()["scroll"].as_f64().unwrap_or(0.0) - before).abs() > 1.0
        })
    };
    let Some((el, _)) = fx.find("probe-scroll") else {
        return ("没找到控件".into(), "无", false);
    };
    let area = el.up_to("AXScrollArea").unwrap_or(el);
    let mut last = String::from("没有滚动条");
    if let Some(bar) = area
        .attr("AXVerticalScrollBar")
        .ok()
        .and_then(|b| b.downcast::<objc2_application_services::AXUIElement>().ok())
        .map(ax::El)
    {
        let r = bar.set_f64("AXValue", if before > 1.0 { 0.0 } else { 0.8 });
        last = code(&Some(r));
        if moved(fx) {
            return (last, "设置滚动条", true);
        }
    }
    let row = if before > 1.0 {
        "probe-first-row"
    } else {
        "probe-last-row"
    };
    if let Some((row, _)) = fx.find(row) {
        let r = row.perform("AXScrollToVisible");
        return (code(&Some(r)), "滚动到可见", moved(fx));
    }
    (last, "设置滚动条", false)
}

fn helper_trust(fx: &Fx) -> Value {
    env::helper_bundles(fx.pid)
        .into_iter()
        .filter(|b| *b != fx.bundle)
        .map(|b| {
            let t = env::trusted_for(&b);
            json!({"bundle": b, "per_app_trust": t})
        })
        .collect()
}

fn physical(t: &Tally) {
    let fx = t.fx;
    say(&format!(
        "⌨️  3 秒后会移动鼠标并向 {} 的测试窗口打字，请先别碰键盘鼠标。",
        fx.name
    ));
    pump(3.0);
    if !fx.to_front() {
        t.put(
            "cg_events",
            false,
            json!({"reason": "could not activate"}),
            "键鼠事件：没能把测试窗口带到前面，未测",
        );
        return;
    }
    pump(0.6);
    let home = env::mouse();
    let safe = |r: [f64; 4]| {
        let p = CGPoint::new(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        let top = env::visible_windows()
            .into_iter()
            .find(|w| {
                let f = w.frame;
                w.layer == 0 && p.x >= f[0] && p.y >= f[1] && p.x < f[0] + f[2] && p.y < f[1] + f[3]
            })
            .map(|w| w.pid);
        (top == Some(fx.pid) && env::frontmost() == fx.pid).then_some(p)
    };

    if let Some(p) = fx.control("button").and_then(safe) {
        let before = fx.model()["button_count"].as_i64().unwrap_or(0);
        click(p);
        let ok = wait_until(1.5, || {
            fx.model()["button_count"].as_i64().unwrap_or(0) > before
        });
        t.put(
            "cg_click",
            ok,
            json!({"app_data_changed": ok}),
            &format!("真实鼠标点击：应用数据{}", moved(ok)),
        );
    } else {
        t.put(
            "cg_click",
            false,
            json!({"reason": "covered"}),
            "真实鼠标点击：测试窗口被挡住，未测",
        );
    }

    if let Some(p) = fx.control("field").and_then(safe) {
        click(p);
        pump(0.4);
        for (op, name, to_pid) in [
            ("cg_key", "真实键盘输入", false),
            ("cg_key_to_pid", "定向键盘输入", true),
        ] {
            let text = || (fx.model()["field"].clone(), fx.model()["field_raw"].clone());
            let before = text();
            if env::frontmost() != fx.pid {
                t.put(
                    op,
                    false,
                    json!({"reason": "lost focus"}),
                    &format!("{name}：测试窗口失去焦点，未测"),
                );
                continue;
            }
            key('7', to_pid.then_some(fx.pid));
            let ok = wait_until(1.5, || text() != before);
            t.put(
                op,
                ok,
                json!({"control_changed": ok}),
                &format!("{name}：输入框{}", moved(ok)),
            );
        }
    }

    if let Some(p) = fx.control("scroll").and_then(safe) {
        CGWarpMouseCursorPosition(p);
        pump(0.2);
        let before = fx.model()["scroll"].as_f64().unwrap_or(0.0);
        let dir = if before > 1.0 { 200 } else { -200 };
        let e = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, dir, 0, 0);
        CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
        let ok = wait_until(1.5, || {
            (fx.model()["scroll"].as_f64().unwrap_or(0.0) - before).abs() > 1.0
        });
        t.put(
            "cg_scroll",
            ok,
            json!({"position_changed": ok}),
            &format!("真实滚轮：位置{}", moved(ok)),
        );
    }
    CGWarpMouseCursorPosition(home);
}

fn click(p: CGPoint) {
    for kind in [
        CGEventType::MouseMoved,
        CGEventType::LeftMouseDown,
        CGEventType::LeftMouseUp,
    ] {
        let e = CGEvent::new_mouse_event(None, kind, p, CGMouseButton::Left);
        CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
        pump(0.06);
    }
}
fn key(c: char, pid: Option<i32>) {
    let u = [c as u16];
    for down in [true, false] {
        let e = CGEvent::new_keyboard_event(None, 0x1A, down);
        unsafe { CGEvent::keyboard_set_unicode_string(e.as_deref(), 1, u.as_ptr()) };
        match pid {
            Some(p) => CGEvent::post_to_pid(p, e.as_deref()),
            None => CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref()),
        }
        pump(0.05);
    }
}

pub fn locked(run: &Run, prefix: &str, fxs: &[Fx]) {
    say("👉 请在 60 秒内锁屏（Ctrl+Cmd+Q）。等 40 秒再解锁。");
    if !wait_until(60.0, env::screen_locked) {
        run.case(
            &format!("{prefix}.locked"),
            "skip",
            json!({"reason": "never locked"}),
            "没有检测到锁屏，已跳过",
        );
        return;
    }
    pump(2.0);
    let p = format!("{prefix}.locked");
    report_access(run, &p, fxs);
    for fx in fxs {
        operations(run, &p, fx, false, false);
    }
    let early = !env::screen_locked();
    run.case(
        &format!("{p}.valid"),
        if early { "fail" } else { "info" },
        json!({"unlocked_early": early}),
        if early {
            "解锁得太早，锁屏这一组请重测"
        } else {
            "锁屏这一组测完了"
        },
    );
    beep();
}
