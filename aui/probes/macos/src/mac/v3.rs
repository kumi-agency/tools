use super::ax::{self, El};
use super::env::{self, pump, wait_until};
use super::fixture::Fx;
use super::v2::scroll;
use crate::out::{say, Run};
use serde_json::json;

fn quietly<T>(act: impl FnOnce() -> T) -> (T, Vec<&'static str>) {
    let before = env::calm();
    let r = act();
    pump(0.2);
    let after = env::calm();
    (r, before.changed(&after))
}
fn quiet_text(d: &[&str]) -> String {
    if d.is_empty() {
        "，没有打扰".into()
    } else {
        format!("，但动到了 {}", d.join("、"))
    }
}
fn res(r: &Result<(), i32>) -> String {
    r.err().map_or("成功".into(), ax::err_name)
}

pub fn fixture(run: &Run, fx: &Fx) {
    if !fx.must_be_background() {
        run.case(
            &format!("v3.{}", fx.name),
            "skip",
            json!({"reason": "in front"}),
            "测试窗口一直在最前面，已跳过",
        );
        return;
    }
    if fx.name == "electron" {
        electron_tree(run, fx);
    }

    for (what, label, key) in [
        ("button", "按钮", "button_count"),
        ("check", "勾选框", "check"),
    ] {
        let id = format!("v3.{}.press.{what}", fx.name);
        let Some((el, _)) = fx.find(&format!("probe-{what}")) else {
            run.case(
                &id,
                "fail",
                json!({"error": "not in tree"}),
                &format!("{label}：控件树里没有"),
            );
            continue;
        };
        let old = fx.model()[key].clone();
        let ui_old = shown(fx, what, &el);
        let (r, d) = quietly(|| el.perform("AXPress"));
        let data = wait_until(1.5, || fx.model()[key] != old);
        let ui = wait_until(1.0, || shown(fx, what, &el) != ui_old);
        run.case(
            &id,
            verdict(data, ui),
            json!({"returned": res(&r), "app_data": data, "ui": ui, "disturbed": d}),
            &format!(
                "后台点{label}：返回{}，界面{}，应用数据{}{}",
                res(&r),
                ch(ui),
                ch(data),
                quiet_text(&d)
            ),
        );
    }

    for (what, label) in [("field", "单行输入框"), ("area", "多行/富文本框")] {
        for (method, mname) in [("AXValue", "直接设值"), ("AXSelectedText", "替换选中文字")]
        {
            for (kind, text) in [
                ("ascii", "abc 123"),
                ("chinese", "验收通过，你好世界"),
                ("emoji", "完成👍🏽ok"),
            ] {
                write_text(run, fx, what, label, method, mname, kind, text);
            }
        }
    }

    let id = format!("v3.{}.set.popup", fx.name);
    if let Some((el, _)) = fx.find("probe-popup") {
        let target = if fx.model()["popup"] == json!("Beta") {
            "Gamma"
        } else {
            "Beta"
        };
        let can = el.settable("AXValue");
        let (r, d) = quietly(|| el.set_text("AXValue", target));
        let data = wait_until(1.5, || fx.model()["popup"] == json!(target));
        let ui = el.text("AXValue").as_deref() == Some(target);
        run.case(
            &id,
            verdict(data, ui),
            json!({"settable": can, "returned": res(&r), "app_data": data, "ui": ui, "disturbed": d}),
            &format!("下拉框设值：返回{}，界面{}，应用数据{}{}", res(&r), ch(ui), ch(data), quiet_text(&d)),
        );
    }

    let ((r, how, ok), d) = quietly(|| scroll(fx));
    run.case(
        &format!("v3.{}.scroll", fx.name),
        if ok { "ok" } else { "fail" },
        json!({"returned": r, "method": how, "position_changed": ok, "disturbed": d}),
        &format!(
            "后台滚动（{how}）：返回{r}，位置{}{}",
            ch(ok),
            quiet_text(&d)
        ),
    );
}

fn ch(b: bool) -> &'static str {
    if b {
        "变了"
    } else {
        "没变"
    }
}
fn verdict(data: bool, ui: bool) -> &'static str {
    match (data, ui) {
        (true, true) => "ok",
        (false, false) => "fail",
        _ => "partial",
    }
}
fn shown(fx: &Fx, what: &str, el: &El) -> Option<String> {
    if what == "check" {
        return el.text("AXValue");
    }
    let (label, _) = fx.find("probe-count")?;
    let mut t = label
        .text("AXValue")
        .filter(|s| !s.is_empty())
        .or_else(|| label.text("AXDescription"));
    if t.is_none() || t.as_deref() == Some("probe-count") {
        ax::walk(&label, 10, &mut |e, _| {
            if e.role() == "AXStaticText" {
                t = e.text("AXValue");
            }
            true
        });
    }
    t
}

fn same(a: &str, b: &str) -> bool {
    let c = |s: &str| {
        s.replace(['\u{feff}', '\u{200b}', '\u{a0}'], " ")
            .trim()
            .to_string()
    };
    c(a) == c(b)
}

#[allow(clippy::too_many_arguments)]
fn write_text(
    run: &Run,
    fx: &Fx,
    what: &str,
    label: &str,
    method: &str,
    mname: &str,
    kind: &str,
    text: &str,
) {
    let id = format!("v3.{}.write.{what}.{method}.{kind}", fx.name);
    fx.tell("reset", what);
    pump(0.2);
    let Some((el, _)) = fx.find(&format!("probe-{what}")) else {
        run.case(
            &id,
            "fail",
            json!({"error": "not in tree"}),
            &format!("{label}：控件树里没有"),
        );
        return;
    };
    let can = el.settable(method);
    let ((steps, r), d) = quietly(|| {
        let mut steps = vec![];
        if method == "AXSelectedText" {
            steps.push(("focus", res(&el.set_bool("AXFocused", true))));
            pump(0.15);
            let len = el.text("AXValue").map_or(0, |t| t.encode_utf16().count());
            steps.push(("select_all", res(&el.select_range(0, len as isize))));
        }
        (steps, el.set_text(method, text))
    });
    let get = |k: &str| fx.model()[k].as_str().unwrap_or("").to_string();
    let data = wait_until(1.5, || same(&get(what), text));
    let raw = same(&get(&format!("{what}_raw")), text);
    let back = el.text("AXValue").unwrap_or_default();
    let ui = same(&back, text);
    let still = env::frontmost() != fx.pid;
    run.case(
        &id,
        verdict(data, raw || ui),
        json!({
            "settable": can, "returned": res(&r), "steps": steps,
            "app_data": data, "control_content": raw, "ax_readback": ui,
            "disturbed": d, "stayed_in_background": still,
        }),
        &format!(
            "{label} {mname} {}：返回{}，界面{}，应用数据{}{}",
            match kind {
                "ascii" => "英文",
                "chinese" => "中文",
                _ => "表情",
            },
            res(&r),
            if raw || ui { "是新内容" } else { "没变" },
            if data { "也更新了" } else { "没更新" },
            quiet_text(&d)
        ),
    );
}

fn electron_tree(run: &Run, fx: &Fx) {
    let count = || ax::walk(&fx.app, 6000, &mut |_, _| true);
    let before = (count(), fx.find("probe-button").is_some());
    let r = fx.wake_web_tree();
    let ok = wait_until(6.0, || fx.find("probe-button").is_some());
    let after = count();
    run.case(
        "v3.electron.manual_accessibility",
        if ok { "ok" } else { "fail" },
        json!({
            "nodes_before": before.0, "web_button_before": before.1,
            "returned": res(&r), "nodes_after": after, "web_button_after": ok,
        }),
        &format!(
            "打开 Electron 控件树：返回{}，节点 {} → {after}，网页按钮{}",
            res(&r),
            before.0,
            if ok { "能找到" } else { "找不到" }
        ),
    );
}


pub struct Plan {
    pub bundle: String,
    pub role: Option<String>,
    pub label: String,
    pub value: Option<String>,
    pub include_text: bool,
}

fn open_app(bundle: &str) -> Option<(i32, El)> {
    let Some(pid) = env::pid_of(bundle) else {
        say(&format!("❌ {bundle} 没有运行。请先自己打开它。"));
        return None;
    };
    let app = El::app(pid);
    let _ = app.set_bool("AXManualAccessibility", true);
    pump(1.5);
    Some((pid, app))
}

pub fn inspect(bundle: &str) {
    let Some((_, app)) = open_app(bundle) else {
        return;
    };
    say("以下内容只显示在屏幕上，不写入结果文件：");
    let mut n = 0;
    let total = ax::walk(&app, 6000, &mut |e, _| {
        let role = e.role();
        let useful = matches!(
            role.as_str(),
            "AXButton"
                | "AXCheckBox"
                | "AXRadioButton"
                | "AXTextField"
                | "AXTextArea"
                | "AXComboBox"
                | "AXPopUpButton"
        );
        if useful && e.text("AXSubrole").as_deref() != Some("AXSecureTextField") {
            if let Some(name) = names(e).into_iter().next() {
                say(&format!("  --role {role} --label \"{name}\""));
                n += 1;
            }
        }
        n < 200
    });
    say(&format!("共 {total} 个节点，列出 {n} 个有名字的控件。"));
}
fn names(e: &El) -> Vec<String> {
    [
        "AXTitle",
        "AXDescription",
        "AXIdentifier",
        "AXDOMIdentifier",
        "AXPlaceholderValue",
    ]
    .iter()
    .filter_map(|a| e.text(a))
    .filter(|s| !s.trim().is_empty())
    .collect()
}

pub fn real_app(run: &Run, p: &Plan) {
    let id = format!("v3.app.{}", p.bundle);
    let Some((pid, app)) = open_app(&p.bundle) else {
        run.case(
            &id,
            "skip",
            json!({"reason": "not running"}),
            "应用没有运行",
        );
        return;
    };
    let mut hits = vec![];
    let nodes = ax::walk(&app, 6000, &mut |e, _| {
        if p.role.as_ref().is_none_or(|r| *r == e.role()) && names(e).contains(&p.label) {
            hits.push(e.clone());
        }
        true
    });
    if hits.len() != 1 {
        run.case(
            &id,
            "skip",
            json!({"matches": hits.len(), "nodes": nodes}),
            &format!(
                "匹配到 {} 个控件，必须正好 1 个，什么都没动。可以加 --role 缩小范围",
                hits.len()
            ),
        );
        return;
    }
    let el = &hits[0];
    let role = el.role();
    if el.text("AXSubrole").as_deref() == Some("AXSecureTextField") {
        run.case(
            &id,
            "skip",
            json!({"reason": "password field"}),
            "这是密码框，不碰",
        );
        return;
    }
    if env::frontmost() == pid {
        say("👉 请点一下终端窗口，让应用退到后台（20 秒内）。");
        if !wait_until(20.0, || env::frontmost() != pid) {
            run.case(
                &id,
                "skip",
                json!({"reason": "in front"}),
                "应用一直在最前面，什么都没动",
            );
            return;
        }
    }
    let old = el.text("AXValue");
    let nodes_before = nodes;
    let (r, d) = quietly(|| match &p.value {
        Some(v) => el.set_text("AXValue", v),
        None => el.perform("AXPress"),
    });
    pump(1.0);
    let now = el.text("AXValue");
    let readback = p
        .value
        .as_ref()
        .map(|v| now.as_deref().is_some_and(|n| same(n, v)));
    let mut data = json!({
        "role": role, "action": if p.value.is_some() { "set_value" } else { "press" },
        "returned": res(&r), "readback_matches": readback, "value_changed": old != now,
        "nodes_before": nodes_before, "nodes_after": ax::walk(&app, 6000, &mut |_, _| true),
        "disturbed": d,
    });
    if p.include_text {
        data["label"] = json!(p.label);
        data["value_after"] = json!(now);
    }
    let v = if r.is_err() || readback == Some(false) {
        "fail"
    } else {
        "partial"
    };
    run.case(
        &id,
        v,
        data,
        &format!(
            "{role}：返回{}{}{}",
            res(&r),
            match readback {
                Some(true) => "，读回是新内容",
                Some(false) => "，读回不是新内容",
                None => "",
            },
            quiet_text(&d)
        ),
    );
}

pub fn questions() -> [(&'static str, &'static str); 2] {
    [
        ("ui_changed", "看一眼应用：界面变了吗？"),
        (
            "data_changed",
            "应用真的收到了吗？（例如保存按钮亮了，或切走再回来内容还在）",
        ),
    ]
}
