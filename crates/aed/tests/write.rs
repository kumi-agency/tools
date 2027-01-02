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
}

#[test]
fn an_empty_input_writes_nothing_unless_that_is_wanted() {
    let workspace = Workspace::with(&[("a.txt", b"a\n")]);
    for file in ["a.txt", "new/b.txt"] {
        for input in [&b""[..], b"\xEF\xBB\xBF"] {
            let output = workspace.run(&["write", file], input);
            assert_eq!(output.exit, 1, "{}", output.text());
            let message = format!(
                "nothing written, exit 1\n{file}: standard input was empty, so what should have \
                 filled it may have failed; to empty the file on purpose, add --empty\n"
            );
            assert_eq!(output.text(), message);
        }
    }
    let json = workspace.run(&["write", "a.txt", "--json"], "").json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["error"]["code"], "empty");
    assert_eq!(workspace.get("a.txt"), b"a\n");
    assert!(!workspace.path("new").exists());

    let output = workspace.run(&["write", "a.txt"], "\n");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.get("a.txt"), b"\n");
    for file in ["a.txt", "new/b.txt"] {
        let output = workspace.run(&["write", "--empty", file], "");
        assert_eq!(output.exit, 0, "{}", output.text());
        assert_eq!(workspace.get(file), b"");
        let output = workspace.run(&["write", file, "--empty"], "x\n");
        assert_eq!(output.exit, 0, "{}", output.text());
        assert_eq!(workspace.text(file).trim_end(), "x");
    }
}

#[test]
fn edits_without_any_text_are_a_mistake() {
    let workspace = Workspace::with(&[("a.txt", b"a\n")]);
    for input in ["", "\n"] {
        let output = workspace.run(&["apply", "a.txt"], input);
        assert_eq!(output.exit, 2, "{}", output.text());
        assert_eq!(workspace.get("a.txt"), b"a\n");
    }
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
