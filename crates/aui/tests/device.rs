mod common;

use common::{Place, entry, phone};
use serde_json::json;

fn shop() -> Place {
    let place = Place::new();
    let entries = json!([
        entry(1, "Button", "Buy", [20, 100, 100, 40]),
        entry(2, "TextField", "Search", [20, 200, 300, 40]),
        entry(3, "Switch", "Gift", [20, 300, 60, 40])
    ]);
    place.device("ui", 1, phone(entries));
    for command in ["tap", "type", "paste", "android", "ios", "button", "swipe"] {
        place.device(command, 1, json!({}));
    }
    place.aui(&["use", "iPhone 17 Pro"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("content:\ne1 [Button] \"Buy\"");
    place
}

#[test]
fn a_tap_goes_to_where_the_control_is_now() {
    let place = shop();
    let moved = json!([
        entry(1, "Button", "Sell", [20, 100, 100, 40]),
        entry(2, "Button", "Buy", [20, 500, 100, 40])
    ]);
    place.device("ui", 2, phone(moved));
    place
        .aui(&["click", "e1"])
        .is(0)
        .has("click e1: unverified")
        .has("+ e4 [Button] \"Sell\"");
    assert_eq!(
        place.calls_of("sim-use tap"),
        ["sim-use tap --point 70,520 --device AAAA-BBBB --json"]
    );
}

#[test]
fn nothing_is_tapped_if_the_control_is_gone_or_another_app_is_there() {
    let place = shop();
    place.device(
        "ui",
        2,
        phone(json!([entry(1, "Button", "Sell", [20, 100, 100, 40])])),
    );
    let said = place.aui(&["--json", "click", "e1"]).is(1).json();
    assert_eq!(said["error"]["code"], "refresh_view");
    let mut other = phone(json!([entry(1, "Button", "Buy", [20, 100, 100, 40])]));
    other["appPackage"] = json!("com.example.other");
    place.device("ui", 3, other);
    place.aui(&["click", "e1"]).is(1);
    let below = phone(json!([entry(1, "Button", "Buy", [20, 900, 100, 40])]));
    place.device("ui", 4, below);
    place
        .aui(&["click", "e1"])
        .is(1)
        .has("outside of the screen");
    let mut disabled = entry(1, "Button", "Buy", [20, 100, 100, 40]);
    disabled["states"] = json!(["disabled"]);
    place.device("ui", 5, phone(json!([disabled])));
    place.aui(&["click", "e1"]).is(1).has("is disabled");
    assert!(place.calls_of("sim-use tap").is_empty());
}

#[test]
fn cached_aliases_are_never_used() {
    let place = shop();
    place.aui(&["click", "e1"]).is(0);
    place.aui(&["type", "e2", "tea"]).is(0);
    place.aui(&["scroll", "down"]).is(0);
    assert!(
        place
            .calls()
            .iter()
            .all(|call| !call.contains('@') && !call.contains('#'))
    );
}

#[test]
fn text_is_typed_or_pasted_as_the_device_needs_it() {
    let place = shop();
    place.aui(&["type", "e2", "green tea"]).is(0);
    place.aui(&["type", "e2", "绿茶 🍵"]).is(0);
    place.aui(&["type", "e2", "two\nlines"]).is(0);
    place.aui(&["type", "e2", "--clear", "x"]).is(0);
    let calls = place.calls();
    let writes: Vec<&String> = calls
        .iter()
        .filter(|call| call.contains("--stdin"))
        .collect();
    assert_eq!(
        writes,
        [
            "sim-use type --stdin --device AAAA-BBBB --json < green tea",
            "sim-use paste --menu-timeout 8 --stdin --device AAAA-BBBB --json < 绿茶 🍵",
            "sim-use paste --menu-timeout 8 --stdin --device AAAA-BBBB --json < two",
            "sim-use paste --replace --menu-timeout 8 --via-menu --target-x 170 --target-y 220 --stdin --device AAAA-BBBB --json < x",
        ]
    );
    assert_eq!(place.calls_of("sim-use tap").len(), 3);
    place.aui(&["use", "Medium_Phone"]).is(0);
    place.aui(&["view"]).is(0);
    place.aui(&["type", "e5", "绿茶"]).is(0);
    place.aui(&["type", "e5", "--clear", "茶"]).is(0);
    let android = place.calls_of("sim-use type --stdin --device emulator-5554");
    assert_eq!(android.len(), 1);
    assert_eq!(
        place.calls_of("sim-use android"),
        ["sim-use android type --clear --stdin --device emulator-5554 --json < 茶"]
    );
}

#[test]
fn a_failed_action_may_have_arrived_all_the_same() {
    let place = shop();
    place.device_fails("tap", 1, "HID send timed out", "Check the screen");
    let said = place.aui(&["--json", "click", "e1"]).is(1).json();
    assert_eq!(said["error"]["code"], "check_effect");
    assert_eq!(said["error"]["retry"], "unsafe");
    assert_eq!(
        said["error"]["message"],
        "HID send timed out; Check the screen"
    );
    place.device_fails("ui", 1, "bridge is missing", "Run android init");
    place.start_again("sim-use", "ui");
    place.aui(&["click", "e1"]).is(125).has("bridge is missing");
    assert_eq!(place.calls_of("sim-use tap").len(), 1);
}

#[test]
fn a_switch_is_held_for_a_moment() {
    let place = shop();
    place.aui(&["click", "e3"]).is(0);
    assert_eq!(
        place.calls_of("sim-use tap"),
        ["sim-use tap --point 50,320 --duration 0.05 --device AAAA-BBBB --json"]
    );
}

#[test]
fn keys_and_buttons_are_those_of_the_device() {
    let place = shop();
    place.aui(&["key", "return"]).is(0);
    place.aui(&["key", "home"]).is(0);
    place
        .aui(&["key", "back"])
        .is(1)
        .has("only home, lock, return");
    place.aui(&["use", "emulator-5554"]).is(0);
    place.aui(&["key", "back"]).is(0);
    place
        .aui(&["key", "return"])
        .is(1)
        .has("only home, back, lock, recents");
    assert_eq!(
        place.calls_of("sim-use ios"),
        ["sim-use ios key 40 --device AAAA-BBBB --json"]
    );
    assert_eq!(place.calls_of("sim-use button").len(), 2);
}

#[test]
fn down_shows_what_is_further_down() {
    let place = shop();
    place.aui(&["scroll", "down"]).is(0);
    place.aui(&["scroll", "right", "e2", "--amount", "2"]).is(0);
    assert_eq!(
        place.calls_of("sim-use swipe"),
        [
            "sim-use swipe --from 200,640 --to 200,160 --device AAAA-BBBB --json",
            "sim-use swipe --from 260,220 --to 80,220 --device AAAA-BBBB --json",
            "sim-use swipe --from 260,220 --to 80,220 --device AAAA-BBBB --json",
        ]
    );
}

#[test]
fn values_and_states_are_shown_once_and_passwords_never() {
    let place = Place::new();
    let mut name = entry(1, "TextField", "Name", [0, 0, 10, 10]);
    name["value"] = json!("Kim");
    name["states"] = json!(["value=\"Kim\"", "focused"]);
    let mut secret = entry(2, "SecureTextField", "Password", [0, 20, 10, 10]);
    secret["value"] = json!("••••");
    let mut code = entry(3, "EditText", "Code", [0, 40, 10, 10]);
    code["value"] = json!("1234");
    code["states"] = json!(["password", "value=\"1234\""]);
    place.device("ui", 1, phone(json!([name, secret, code])));
    place.aui(&["use", "AAAA-BBBB"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("e1 [TextField] \"Name\" value=\"Kim\" (focused)")
        .has("e2 [SecureTextField] \"Password\" value=(hidden)")
        .has("e3 [EditText] \"Code\" value=(hidden) (password)")
        .lacks("1234");
}

#[test]
fn a_crash_is_passed_on() {
    let place = Place::new();
    let mut crashed = phone(json!([entry(1, "Button", "Close app", [0, 0, 10, 10])]));
    crashed["crashDialog"] = json!({"app": "Shop"});
    place.device("ui", 1, crashed);
    place.aui(&["use", "AAAA-BBBB"]).is(0);
    place.aui(&["view"]).is(0).has("an app has crashed");
}

#[test]
fn scrolling_moves_a_control_to_another_region_but_keeps_its_number() {
    let place = shop();
    let mut moved = entry(1, "Button", "Buy", [20, 20, 100, 40]);
    moved["region"] = json!({"kind": "top"});
    moved["depth"] = json!(7);
    let more = entry(2, "Button", "More", [20, 500, 100, 40]);
    place.device("ui", 2, phone(json!([moved, more])));
    place
        .aui(&["scroll", "down"])
        .is(0)
        .lacks("Buy")
        .has("+ e4 [Button] \"More\"");
}

#[test]
fn a_field_without_a_label_keeps_its_number_when_its_text_changes() {
    let place = Place::new();
    let with = |text: &str| {
        let mut field = entry(1, "TextField", text, [0, 0, 100, 40]);
        field["value"] = json!(text);
        phone(json!([field]))
    };
    place.device("ui", 1, with("Search"));
    place.device("ui", 2, with("Search"));
    place.device("ui", 3, with("Wifi"));
    place.device("tap", 1, json!({}));
    place.device("type", 1, json!({}));
    place.aui(&["use", "AAAA-BBBB"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("e1 [TextField] value=\"Search\"");
    place
        .aui(&["type", "e1", "wifi"])
        .is(0)
        .has("~ e1 [TextField] value=\"Wifi\"");
}

#[test]
fn a_field_is_named_by_its_hint_and_not_by_its_text() {
    let place = Place::new();
    let with = |text: &str| {
        let mut field = entry(1, "TextField", text, [0, 0, 100, 40]);
        field["hint"] = json!("Search settings");
        phone(json!([field]))
    };
    place.device("ui", 1, with("Search settings"));
    place.device("ui", 2, with("Search settings"));
    place.device("ui", 3, with("显示"));
    place.device("tap", 1, json!({}));
    place.device("type", 1, json!({}));
    place.aui(&["use", "emulator-5554"]).is(0);
    place
        .aui(&["view"])
        .is(0)
        .has("e1 [TextField] \"Search settings\"\n");
    place
        .aui(&["type", "e1", "显示"])
        .is(0)
        .has("~ e1 [TextField] \"Search settings\" value=\"显示\"");
}

#[test]
fn a_page_that_opens_late_is_still_seen() {
    let place = shop();
    let next = phone(json!([entry(1, "Button", "Pay", [20, 100, 100, 40])]));
    place.device("ui", 6, next);
    place.aui(&["click", "e1"]).is(0).has("[Button] \"Pay\"");
}
