mod common;

use common::Workspace;

#[test]
fn a_file_gets_the_whole_content_and_keeps_its_form() {
    let workspace = Workspace::with(&[("a.txt", b"a\r\nb\r\nc")]);
    let output = workspace.run(&["write", "a.txt"], "a\nB\n@@ replace\nc\n");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert!(output.out.contains("+2 -1"), "{}", output.out);
    assert_eq!(workspace.get("a.txt"), b"a\r\nB\r\n@@ replace\r\nc");
    let id = workspace.undo_id(&output);
    let output = workspace.run(&["undo", &id, "a.txt"], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.get("a.txt"), b"a\r\nb\r\nc");

    let output = workspace.run(&["write", "a.txt"], "a\nb\nc\n");
    assert!(output.out.contains("unchanged"), "{}", output.out);
    let output = workspace.run(&["write", "new/b.txt"], "x\n");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.get("new/b.txt"), b"x\n");
    let output = workspace.run(&["write", "a.txt"], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.get("a.txt"), b"");
}

#[test]
fn what_is_protected_stays_so() {
    let workspace = Workspace::with(&[(".env", b"A=1\n"), ("Cargo.lock", b"a\n")]);
    for file in [".env", "Cargo.lock", "../out.txt"] {
        let output = workspace.run(&["write", file], "x\n");
        assert_eq!(output.exit, 2, "{file}: {}", output.text());
    }
    assert_eq!(workspace.get(".env"), b"A=1\n");
    let output = workspace.run(&["write", "a", "b"], "x\n");
    assert_eq!(output.exit, 2, "{}", output.text());
}
