mod common;

use std::time::{Duration, Instant};

use common::{Place, button, window};
use serde_json::json;

fn notes() -> Place {
    let place = Place::new();
    place.desktop("snapshot", 1, window("s1", json!([button(1, "New")])));
    place.desktop("click", 1, json!({}));
    place.desktop("screenshot", 1, json!({}));
    place.aui(&["use", "Notes"]).is(0);
    place.aui(&["view"]).is(0);
    place
}

fn ask(place: &Place, message: &str) -> String {
    let said = place.aui(&["--json", "handoff", message]).is(0).json();
    said["data"]["handoff"]["id"].as_str().unwrap().to_owned()
}

#[test]
fn a_rejection_comes_back_with_its_comment_and_the_screen() {
    let place = notes();
    let id = ask(&place, "看看新建按钮");
    place
        .aui(&["wait", "--timeout", "1s"])
        .is(75)
        .has(&format!("aui wait {id}"));
    place.person(&["reject", "窄屏下被遮挡了一半"]).is(0);
    place
        .aui(&["wait"])
        .is(10)
        .has("REJECTED")
        .has("answered in a terminal")
        .has("comment: \"窄屏下被遮挡了一半\"")
        .has("e1 [button] \"New\"");
    let said = place.aui(&["--json", "wait", &id]).is(10).json();
    assert_eq!(said["ok"], true);
    assert_eq!(said["data"]["handoff"]["state"], "rejected");
}

#[test]
fn passing_is_0_and_can_be_read_again_by_any_session() {
    let place = notes();
    let id = ask(&place, "ok?");
    place.person(&["pass", &id]).is(0);
    place.aui(&["wait", &id]).is(0).has("PASSED");
    place
        .aui(&["wait", &id, "--session", "other"])
        .is(0)
        .has("PASSED")
        .lacks("e1 ");
    place
        .person(&["reject", &id, "too late"])
        .is(1)
        .has("closed already: passed");
}

#[test]
fn nothing_is_operated_while_a_person_has_it() {
    let place = notes();
    let id = ask(&place, "ok?");
    for args in [
        &["click", "e1"][..],
        &["type", "e1", "x"],
        &["key", "return"],
        &["scroll", "down", "e1"],
    ] {
        let started = Instant::now();
        let said = place.aui(&[&["--json"][..], args].concat()).is(75).json();
        assert_eq!(said["error"]["code"], "wait_human");
        assert_eq!(said["error"]["delivery"], "not_delivered");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    place.aui(&["use", "Notes", "--session", "other"]).is(0);
    place.aui(&["key", "return", "--session", "other"]).is(75);
    place.aui(&["view"]).is(0);
    place.aui(&["handoff", "again?"]).is(75).has(&id);
    let done = ["click", "type", "press", "scroll"];
    assert!(
        done.iter()
            .all(|one| place.calls_of(&format!("agent-desktop {one}")).is_empty())
    );
    place.aui(&["cancel", &id]).is(0);
    place.aui(&["click", "e1"]).is(0);
    place
        .aui(&["wait", &id])
        .is(1)
        .has("cancelled without an answer");
}

#[test]
fn an_agent_cannot_answer_itself() {
    let place = notes();
    let id = ask(&place, "ok?");
    place
        .aui(&["pass", &id])
        .is(125)
        .has("only a person can answer");
    place.aui(&["reject", &id, "no"]).is(125);
    place.aui(&["wait", &id, "--timeout", "1s"]).is(75);
}

#[test]
fn an_answer_ends_the_wait() {
    let place = notes();
    let id = ask(&place, "ok?");
    let mut waiting = place.command(&["wait", &id, "--timeout", "60s"]);
    let waiting = waiting
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    place.person(&["pass"]).is(0);
    let output = waiting.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_question_stands_only_for_its_time() {
    let place = notes();
    place.aui(&["handoff", "quick?", "--expires", "1s"]).is(0);
    place
        .aui(&["wait", "--timeout", "10s"])
        .is(1)
        .has("expired without an answer");
    place.aui(&["click", "e1"]).is(0);
}

#[test]
fn with_several_open_a_person_names_one() {
    let place = notes();
    let first = ask(&place, "first?");
    place.aui(&["use", "desktop:w-2"]).is(0);
    let second = ask(&place, "second?");
    place.person(&["pass"]).is(125).has(&first).has(&second);
    place
        .person(&["pass", &second, "fine"])
        .is(0)
        .has("second?");
    place.person(&["pass"]).is(0).has("first?");
    place.person(&["pass"]).is(1).has("no handoff waits");
    place.aui(&["status"]).is(0).lacks("handoff:");
}
