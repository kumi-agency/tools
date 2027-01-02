mod common;

use common::Place;

const COMMANDS: [&str; 14] = [
    "targets", "use", "status", "view", "click", "type", "key", "scroll", "screen", "handoff",
    "wait", "pass", "reject", "cancel",
];

#[test]
fn every_command_has_a_skill_with_its_options() {
    let place = Place::empty();
    let whole = place.aui(&["skills"]).is(0);
    for command in COMMANDS {
        assert!(whole.out.contains(&format!("aui {command}")), "{command}");
        let skill = place
            .aui(&["skills", command])
            .is(0)
            .has(&format!("# aui {command}\n"));
        let help = place.aui(&[command, "--help"]).is(0);
        assert_eq!(skill.out, help.out);
        assert!(skill.out.contains("Usage: `aui "), "{command}");
        assert!(!skill.out.contains("{{"), "{command}");
    }
    place.aui(&["skills", "rules"]).is(0).has("Exit codes");
    place
        .aui(&["skills", "clik"])
        .is(125)
        .has("aui skills click");
    place.aui(&[]).is(0).has("name: aui");
}

#[test]
fn a_wrong_call_is_explained() {
    let place = Place::empty();
    place.aui(&["click", "Save"]).is(125).has("as in e4");
    place.aui(&["clik", "e1"]).is(125).has("click");
    place.aui(&["wait", "--timeout", "5"]).is(125).has("110s");
    let said = place.aui(&["--json", "click"]).is(125).json();
    assert_eq!(said["error"]["code"], "usage");
}
