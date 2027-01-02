mod common;

use common::{Place, button, field, text, window};
use serde_json::json;

fn notes() -> Place {
    let place = Place::new();
    let children = json!([button(1, "New"), field(2, "Title", ""), text("3 notes")]);
    place.desktop("snapshot", 1, window("s1", children));
    place.aui(&["use", "Notes"]).is(0);
    place
}

#[test]
fn lists_both_kinds_of_targets_and_no_real_iphone() {
    let place = Place::new();
    place
        .aui(&["targets"])
        .is(0)
        .has("desktop:w-1 Notes \"All notes\"")
        .has("ios:AAAA-BBBB iPhone 17 Pro \"iOS 27.0\"")
        .has("android:emulator-5554 Medium_Phone")
        .lacks("My iPhone");
}

#[test]
fn one_program_is_enough() {
    let place = Place::new();
    std::fs::remove_file(place.folder.join("sim-use")).unwrap();
    place
        .aui(&["targets"])
        .is(0)
        .has("desktop:w-1")
        .has("sim-use is not installed (brew install lycorp-jp/tap/sim-use)");
    place.aui(&["status"]).is(0).has("sim-use is not installed");
}

#[test]
fn never_guesses_a_target() {
    let place = Place::new();
    place.aui(&["view"]).is(125).has("no target yet");
    place
        .aui(&["use", "Mail"])
        .is(125)
        .has("desktop:w-2")
        .has("desktop:w-3");
    place.aui(&["use", "Nope"]).is(125);
    place.aui(&["view"]).is(125);
    place.aui(&["use", "desktop:w-3"]).is(0).has("Draft");
}

#[test]
fn a_click_goes_to_the_control_of_the_latest_screen() {
    let place = notes();
    place
        .aui(&["view"])
        .is(0)
        .has("e1 [button] \"New\"\ne2 [textfield] \"Title\" value=\"\"\n[statictext] \"3 notes\"");
    let after = json!([
        button(1, "Undo"),
        button(2, "New"),
        field(3, "Title", ""),
        text("4 notes")
    ]);
    place.desktop("snapshot", 2, window("s2", after));
    place.desktop(
        "click",
        1,
        json!({"disposition": {"delivery": "delivered_unverified"}}),
    );
    place
        .aui(&["click", "e1"])
        .is(0)
        .has("click e1: unverified\n")
        .has("- [statictext] \"3 notes\"\n+ e3 [button] \"Undo\"\n+ [statictext] \"4 notes\"")
        .lacks("e2 ");
    place.aui(&["click", "e1"]).is(0);
    let clicks = place.calls_of("agent-desktop click");
    assert_eq!(
        clicks,
        ["agent-desktop click @s1:e1", "agent-desktop click @s2:e2"]
    );
}

#[test]
fn a_number_that_is_gone_is_refused_and_never_used_again() {
    let place = notes();
    place.aui(&["view"]).is(0);
    place.desktop("snapshot", 2, window("s2", json!([field(1, "Title", "")])));
    place.desktop(
        "snapshot",
        3,
        window("s3", json!([button(1, "New"), field(2, "Title", "")])),
    );
    place
        .aui(&["view"])
        .is(0)
        .has("e2 [textfield]")
        .lacks("e1 ");
    let said = place.aui(&["--json", "click", "e1"]).is(1).json();
    assert_eq!(said["error"]["code"], "refresh_view");
    assert_eq!(said["error"]["retry"], "safe");
    assert_eq!(said["next"], "aui view");
    place.aui(&["view"]).is(0).has("e3 [button] \"New\"");
    assert!(place.calls_of("agent-desktop click").is_empty());
}

#[test]
fn says_what_a_failure_means() {
    let place = notes();
    place.aui(&["view"]).is(0);
    let cases = [
        ("STALE_REF", "not_delivered", 1, "refresh_view", "safe"),
        ("POLICY_DENIED", "not_delivered", 1, "needs_headed", "safe"),
        (
            "PERM_DENIED",
            "not_delivered",
            125,
            "grant_permission",
            "safe",
        ),
        (
            "APP_UNRESPONSIVE",
            "delivery_uncertain",
            1,
            "check_effect",
            "unsafe",
        ),
        ("SOMETHING_NEW", "unknown", 1, "check_effect", "unsafe"),
    ];
    for (known, delivery, exit, code, retry) in cases {
        place.desktop_fails("click", 1, known, delivery);
        let said = place.aui(&["--json", "click", "e1"]).is(exit).json();
        assert_eq!(said["ok"], false);
        assert_eq!(said["error"]["code"], code, "{known}");
        assert_eq!(said["error"]["retry"], retry, "{known}");
        assert_eq!(said["error"]["backend"]["code"], known);
    }
    place
        .aui(&["click", "e1"])
        .has("look before you do it again");
    assert!(place.calls().iter().all(|call| !call.contains("--headed")));
}

#[test]
fn an_answer_that_cannot_be_read_is_no_success() {
    let place = notes();
    place.aui(&["view"]).is(0);
    place.answer("agent-desktop", "click", 1, "Segmentation fault\n");
    let said = place.aui(&["--json", "click", "e1"]).is(1).json();
    assert_eq!(said["error"]["code"], "check_effect");
    place.answer("agent-desktop", "snapshot", 1, "{}\n");
    place.aui(&["view"]).is(125);
}

#[test]
fn text_goes_through_standard_input() {
    let place = notes();
    place.aui(&["view"]).is(0);
    let done = json!({"disposition": {"delivery": "delivered_verified"}});
    place.desktop("type", 1, done.clone());
    place.desktop("set-value", 1, done);
    place.desktop(
        "snapshot",
        2,
        window("s2", json!([field(1, "Title", "验收 日本語")])),
    );
    place
        .aui(&["type", "e2", "验收 日本語"])
        .is(0)
        .has("type e2: delivered")
        .has("~ e2 [textfield] \"Title\" value=\"验收 日本語\"");
    place.aui(&["type", "e2", "--clear", "-x"]).is(0);
    let calls = place.calls();
    assert!(calls.contains(&"agent-desktop type --stdin @s1:e2 < 验收 日本語".to_owned()));
    assert!(calls.contains(&"agent-desktop set-value --stdin @s2:e1 < -x".to_owned()));
}

#[test]
fn headed_is_only_passed_on_when_it_was_given() {
    let place = notes();
    place.aui(&["view"]).is(0);
    place.desktop(
        "press",
        1,
        json!({"disposition": {"delivery": "delivered_unverified"}}),
    );
    place
        .aui(&["key", "cmd+s", "--headed"])
        .is(0)
        .has("nothing visible has changed");
    place.aui(&["key", "escape"]).is(0);
    let calls = place.calls_of("agent-desktop");
    assert!(calls.contains(&"agent-desktop --headed press --window-id w-1 cmd+s".to_owned()));
    assert!(calls.contains(&"agent-desktop press --window-id w-1 escape".to_owned()));
}

#[test]
fn equal_controls_are_told_apart_by_what_stands_before_them() {
    let place = Place::new();
    let row = |at: u32, name: &str| [text(name), button(at, "Delete")];
    let rows = |names: [&str; 3]| {
        let rows = (1..).zip(names).flat_map(|(at, name)| row(at, name));
        json!(rows.collect::<Vec<_>>())
    };
    place.desktop("snapshot", 1, window("s1", rows(["milk", "bread", "salt"])));
    place.desktop("snapshot", 2, window("s2", rows(["bread", "salt", "milk"])));
    place.desktop("click", 1, json!({}));
    place.aui(&["use", "Notes"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("\"milk\"\ne1 [button] \"Delete\"\n[statictext] \"bread\"\ne2 ");
    place
        .aui(&["view"])
        .is(0)
        .has("\"bread\"\ne2 [button] \"Delete\"\n[statictext] \"salt\"\ne3 ");
    place.aui(&["click", "e1"]).is(0);
    assert_eq!(
        place.calls_of("agent-desktop click"),
        ["agent-desktop click @s2:e3"]
    );
}

#[test]
fn shows_menus_and_dialogs_of_the_window_once() {
    let place = notes();
    let surfaces = json!({"surfaces": [
        {"id": "w-1", "type": "window", "title": "All notes, edited"},
        {"id": "w-9", "type": "sheet", "title": "Save?"}
    ]});
    place.desktop("list-surfaces", 1, surfaces);
    let sheet = window("s2", json!([button(1, "Discard"), button(2, "Cancel")]));
    place.desktop("snapshot", 2, sheet);
    place
        .aui(&["view"])
        .is(0)
        .has("\"All notes, edited\"")
        .has("sheet Save?:\ne3 [button] \"Discard\"\ne4 [button] \"Cancel\"");
    let both = json!([button(1, "New"), button(2, "Discard"), button(3, "Cancel")]);
    place.desktop("snapshot", 3, window("s3", both));
    place.desktop(
        "snapshot",
        4,
        window("s4", json!([button(1, "Discard"), button(2, "Cancel")])),
    );
    place.aui(&["view"]).is(0).lacks("sheet Save?");
}

#[test]
fn says_what_it_leaves_out() {
    let place = Place::new();
    let mut children: Vec<_> = (1..=40)
        .map(|at| button(at, &format!("Button {at}")))
        .collect();
    children[39]["states"] = json!(["offscreen"]);
    children[38]["states"] = json!(["hidden"]);
    let mut all = window("s1", json!(children));
    all["complete"] = json!(false);
    place.desktop("snapshot", 1, all);
    place.aui(&["use", "Notes"]).is(0);
    place
        .aui(&["view", "--max-chars", "300"])
        .is(0)
        .has("more lines")
        .has("INCOMPLETE")
        .has("1 more are out of sight")
        .lacks("Button 38");
    place
        .aui(&["view", "--find", "button 38"])
        .is(0)
        .has("e38 [button] \"Button 38\"");
    place
        .aui(&["view", "--all"])
        .is(0)
        .has("Button 40")
        .lacks("Button 39");
}

#[test]
fn a_password_is_never_printed() {
    let place = Place::new();
    let mut secret = field(1, "Password", "hunter2");
    secret["states"] = json!(["secure"]);
    place.desktop("snapshot", 1, window("s1", json!([secret])));
    place.aui(&["use", "Notes"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("value=(hidden)")
        .lacks("hunter2");
    place.aui(&["view", "--json"]).is(0).lacks("hunter2");
}

#[test]
fn a_picture_has_to_be_there() {
    let place = notes();
    place.desktop("screenshot", 1, json!({"path": "shot.png"}));
    place
        .aui(&["screen", "shot.png"])
        .is(125)
        .has("no picture was written");
    std::fs::write(place.folder.join("shot.png"), "png").unwrap();
    place
        .aui(&["screen", "shot.png"])
        .is(0)
        .has("shot.png (1 KB)");
}

#[test]
fn status_reads_the_target_and_does_not_trust_a_granted_permission() {
    let place = notes();
    place.desktop_fails("snapshot", 1, "PERM_DENIED", "not_delivered");
    place
        .aui(&["status"])
        .is(0)
        .has("accessibility granted")
        .has("reads: NO, about PERM_DENIED");
    place.desktop("version", 1, json!({"version": "1.5.0"}));
    place
        .aui(&["status"])
        .is(0)
        .has("1.5.0, not tested, only 1.4.1 is");
}

#[test]
fn the_dialog_for_the_person_is_no_target() {
    let place = Place::new();
    let windows = json!([
        {"id": "w-1", "app_name": "Notes", "title": "All notes"},
        {"id": "w-7", "app_name": "osascript", "title": "aui h7k2m"}
    ]);
    place.desktop("list-windows", 1, windows);
    place.aui(&["targets"]).is(0).lacks("w-7");
    place.aui(&["use", "desktop:w-7"]).is(125);
}
