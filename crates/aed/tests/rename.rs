mod common;

use common::{Workspace, link};
use serde_json::json;

fn project() -> Workspace {
    Workspace::with(&[
        ("src/a.py", b"from b import old\r\nold(1)\r\nmy_old = 2\r\n"),
        ("src/deep/b.py", b"def old():\n    return 'old old'\n"),
        ("tests/test_old.py", b"new = 1\nold()\n"),
        ("README", b"nothing here\n"),
    ])
}

#[test]
fn a_name_changes_in_all_files_and_comes_back() {
    let workspace = project();
    let before = workspace.files();
    let output = workspace.run(&["rename", "old", "new", "src", "tests"], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    let id = workspace.undo_id(&output);
    assert_eq!(
        output.out,
        format!(
            "renamed old to new: 6 places in 3 files (undo: {id})\n\
             src/a.py: 2\n\
             src/deep/b.py: 3\n\
             tests/test_old.py: 1\n\
             check: 'new' was there before, so two things may now share the name: tests/test_old.py:1\n\
             check: longer words with it stay: my_old (src/a.py:3)\n\
             check: names of files stay: tests/test_old.py\n"
        )
    );
    let a = "from b import new\r\nnew(1)\r\nmy_old = 2\r\n";
    assert_eq!(workspace.text("src/a.py"), a);
    let b = "def new():\n    return 'new new'\n";
    assert_eq!(workspace.text("src/deep/b.py"), b);

    let output = workspace.run(&["undo", &id], "");
    assert_eq!(output.exit, 2);
    let command = format!("aed undo {id} src tests\n");
    assert!(output.error.ends_with(&command), "{}", output.error);
    let output = workspace.run(&["undo", &id, "src"], "");
    assert!(output.error.contains(&command), "{}", output.error);
    let output = workspace.run(&["undo", &id, "src", "tests"], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.files(), before);
    let again = workspace.undo_id(&output);
    let output = workspace.run(&["undo", &again, "."], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    assert_eq!(workspace.text("src/a.py"), a);
}

#[test]
fn a_preview_shows_the_new_lines_and_writes_nothing() {
    let workspace = project();
    let before = workspace.files();
    for option in ["--preview", "--dry-run"] {
        let output = workspace.run(&["rename", "old", "new", "src", option], "");
        assert_eq!(output.exit, 0, "{}", output.text());
        assert_eq!(
            output.out,
            "would rename old to new: 5 places in 2 files\n\
             src/a.py: 2\n    1 from b import new\n    2 new(1)\n\
             src/deep/b.py: 3\n    1 def new():\n    2     return 'new new'\n\
             check: longer words with it stay: my_old (src/a.py:3)\n"
        );
    }
    let args = [
        "rename",
        "old",
        "new",
        "src",
        "--preview",
        "--max-chars",
        "30",
    ];
    let output = workspace.run(&args, "");
    assert!(output.out.contains("\n      ...\nsrc/deep/b.py: 3\n"));
    assert!(output.out.contains("\nfull diff: "), "{}", output.out);
    let output = workspace.run(&["rename", "old", "new", "src", "--preview", "--json"], "");
    let json = output.json();
    assert_eq!(json["data"]["files"][0]["outcome"], "planned");
    assert_eq!(json["data"]["rename"]["parts"][0]["word"], "my_old");
    assert_eq!(json["data"]["undo"], json!(null));
    assert_eq!(workspace.files(), before);
}

#[test]
fn only_whole_words_count() {
    let text = "port ports import_port --wait-port a.port $port 端port port端 PORT\n";
    for (old, new, expected) in [
        (
            "port",
            "$1${2}",
            "$1${2} ports import_port --wait-$1${2} a.$1${2} $$1${2} 端port port端 PORT\n",
        ),
        (
            "--wait-port",
            "-w",
            "port ports import_port -w a.port $port 端port port端 PORT\n",
        ),
        (
            "a.port",
            "b::port",
            "port ports import_port --wait-port b::port $port 端port port端 PORT\n",
        ),
        (
            "PORT",
            "$$1 $x $$$",
            "port ports import_port --wait-port a.port $port 端port port端 $$1 $x $$$\n",
        ),
    ] {
        let workspace = Workspace::with(&[("a.txt", text.as_bytes())]);
        let output = workspace.run(&["rename", "--", old, new, "a.txt"], "");
        assert_eq!(output.exit, 0, "{old}: {}", output.text());
        assert_eq!(workspace.text("a.txt"), expected, "{old}");
    }
}

#[test]
fn some_files_are_left_out() {
    let marked = concat!("# @", "generated\nold\n");
    let wide: Vec<u8> = "\u{FEFF}old\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let workspace = Workspace::with(&[
        (".gitignore", b"out/\n"),
        (".github/ci.yml", b"old\n"),
        (".git/config", b"old\n"),
        (".jj/x", b"old\n"),
        ("out/x.txt", b"old\n"),
        (".env", b"old=1\n"),
        ("go.sum", b"old old\n"),
        ("yarn.lock", b"other\n"),
        ("made.py", marked.as_bytes()),
        ("data.bin", b"\0old\0"),
        ("other.bin", b"\0\0"),
        ("wide.txt", &wide),
    ]);
    link("wide.txt", workspace.path("link.txt"));
    let output = workspace.run(&["rename", "old", "new", "."], "");
    assert_eq!(output.exit, 0, "{}", output.text());
    let lines: Vec<&str> = output.out.lines().skip(1).collect();
    assert_eq!(lines[..2], [".github/ci.yml: 1", "wide.txt: 1"]);
    for part in [
        "check: .env can hold secrets",
        "check: data.bin has it 1 time, but ",
        "check: go.sum has it 2 times, but is a lock file",
        "check: made.py has it 1 time, but is a generated file",
    ] {
        assert!(output.out.contains(part), "{part}: {}", output.out);
    }
    assert_eq!(lines.len(), 6, "{}", output.out);
    let args = ["rename", "old", "new", ".", "--allow-generated"];
    let output = workspace.run(&args, "");
    assert!(output.out.contains("\ngo.sum: 2\nmade.py: 1\n"));
    assert!(
        output.out.contains("\nto undo: aed undo "),
        "{}",
        output.out
    );
    assert_eq!(workspace.text("out/x.txt"), "old\n");
    assert_eq!(workspace.text(".env"), "old=1\n");
}

#[test]
fn nothing_is_written_if_a_path_cannot_be_used() {
    let workspace = project();
    workspace.put("go.sum", "old\n");
    let before = workspace.files();
    for (args, exit, expected) in [
        (&["old", "new"][..], 2, "name files or directories as well"),
        (&["old", "old", "src"], 2, "the same as the old"),
        (&["", "new", "src"], 2, "has to be one line of text"),
        (&["old", "a\nb", "src"], 2, "has to be one line of text"),
        (
            &["old", "new", "src", "gone"],
            2,
            "gone: no such file or directory",
        ),
        (
            &["old", "new", "src", "go.sum"],
            2,
            "go.sum: is a lock file",
        ),
        (
            &["old", "new", "src", ".."],
            2,
            "; to allow it, add --root ",
        ),
        (
            &["my", "new", "src"],
            1,
            "'my' is no whole word in 2 files\nlonger words with it stay: my_old (src/a.py:3)",
        ),
    ] {
        let args: Vec<&str> = std::iter::once("rename")
            .chain(args.iter().copied())
            .collect();
        let output = workspace.run(&args, "");
        assert_eq!(output.exit, exit, "{args:?}: {}", output.text());
        assert!(
            output.error.contains(expected),
            "{args:?}: {}",
            output.error
        );
    }
    assert_eq!(workspace.files(), before);
}
