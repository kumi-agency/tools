mod common;

use common::{Output, Workspace, finish};
use serde_json::{Value, json};

fn script(workspace: &Workspace, options: &[&str], code: &str) -> Output {
    let command = workspace.command(&[&["eval", "-"], options].concat());
    finish(command, code)
}

fn returned(output: &Output) -> Value {
    assert_eq!(output.exit, 0, "{output:?}");
    serde_json::from_str(&output.out).unwrap_or_else(|_| panic!("{output:?}"))
}

fn with_code() -> Workspace {
    let workspace = Workspace::new();
    std::fs::create_dir_all(workspace.path("src")).unwrap();
    std::fs::create_dir_all(workspace.path("tests")).unwrap();
    let code = "use std::fs;\n\n/// Opens. Never .unwrap() it.\n///\n/// # Panics\n#[must_use]\n\
                pub fn open(a: Option<u8>) -> u8 {\n    let text = \"é 😀 .unwrap()\";\n    \
                fn inner() { None::<u8>.unwrap(); }\n    a.unwrap(); inner(); a.unwrap()\n}\n\n\
                struct Reader;\nimpl Reader {\n    fn close(&self) {}\n}\n\n\
                #[cfg(test)]\nmod checks {\n    #[test]\n    fn t() { None::<u8>.unwrap(); }\n}\n";
    workspace.put("src/a.rs", code);
    workspace.put(
        "src/b.py",
        "def f(x):\n    return f\"{x + 'q'} unwrap\"  # unwrap\n",
    );
    workspace.put("tests/test_b.py", "def test_f():\n    f(1)\n");
    workspace.put("notes.txt", "unwrap\r\nlast\r\n");
    workspace
}

#[test]
fn symbols_have_the_code_that_is_theirs() {
    let workspace = with_code();
    let code = r"
const all = await ash.symbols(['src', 'tests']);
const count = s => (s.code.match(/\.unwrap\(\)/g) ?? []).length;
const open = all.find(s => s.name === 'open');
return {
  all: all.map(s => [s.file.replace(/\\/g, '/'), s.line, s.end, s.kind, s.full, s.test, count(s)]),
  open: [open.start, open.above, open.text.split('\n').length, open.parent],
  close: all.find(s => s.name === 'close').parent.full,
  shown: `${open}`.replace(/\\/g, '/'),
  keys: Object.keys(open),
};
";
    let found = returned(&script(&workspace, &[], code));
    let expected = json!([
        ["src/a.rs", 7, 11, "function", "open", false, 2],
        ["src/a.rs", 9, 9, "function", "open::inner", false, 1],
        ["src/a.rs", 13, 13, "struct", "Reader", false, 0],
        ["src/a.rs", 14, 16, "impl", "Reader", false, 0],
        ["src/a.rs", 15, 15, "method", "Reader::close", false, 0],
        ["src/a.rs", 19, 22, "module", "checks", true, 0],
        ["src/a.rs", 21, 21, "function", "checks::t", true, 1],
        ["src/b.py", 1, 2, "function", "f", false, 0],
        ["tests/test_b.py", 1, 2, "function", "test_f", true, 0],
    ]);
    assert_eq!(found["all"], expected, "{found}");
    let above = "/// Opens. Never .unwrap() it.\n///\n/// # Panics\n#[must_use]\n";
    assert_eq!(found["open"], json!([3, above, 10, null]));
    assert_eq!(found["close"], "Reader");
    assert_eq!(found["shown"], "src/a.rs:7 open");
    let keys = [
        "file",
        "line",
        "end",
        "kind",
        "name",
        "full",
        "signature",
        "test",
    ];
    assert_eq!(found["keys"], json!(keys));
}

#[test]
fn a_match_knows_where_it_is() {
    let workspace = with_code();
    let code = r"
const hits = await ash.search(/(un)wrap/, ['notes.txt', 'src', 'tests']);
const place = h => [h.file.replace(/\\/g, '/'), h.line, h.in, h.isCode, h.symbol?.name ?? null];
console.log((await ash.search('unwrap', 'src/b.py')).at(-1));
return {
  hits: hits.map(place), groups: hits[0].groups, text: hits[0].text,
  ignoring: (await ash.search(/UNWRAP/i, 'notes.txt')).length,
  glob: (await ash.search('unwrap', '.', { glob: '*.txt' })).length,
  lines: [await ash.read('notes.txt'), await ash.read('notes.txt:2'), await ash.read('src/b.py:1-2')],
  files: (await ash.files('.', { match: /^last/ })).map(f => [f.file, f.language, f.lines]),
};
";
    let output = script(&workspace, &[], code);
    let found = returned(&output);
    let expected = json!([
        ["notes.txt", 1, null, true, null],
        ["src/a.rs", 3, "open", false, "open"],
        ["src/a.rs", 8, "open", false, "open"],
        ["src/a.rs", 9, "open::inner", true, "inner"],
        ["src/a.rs", 10, "open", true, "open"],
        ["src/a.rs", 10, "open", true, "open"],
        ["src/a.rs", 21, "checks::t", true, "t"],
        ["src/b.py", 2, "f", false, "f"],
        ["src/b.py", 2, "f", false, "f"],
    ]);
    assert_eq!(found["hits"], expected, "{found}");
    assert_eq!(
        (&found["groups"], &found["text"]),
        (&json!(["un"]), &json!("unwrap"))
    );
    assert_eq!((&found["ignoring"], &found["glob"]), (&json!(1), &json!(1)));
    let lines = json!([
        "unwrap\nlast\n",
        "last",
        "def f(x):\n    return f\"{x + 'q'} unwrap\"  # unwrap"
    ]);
    assert_eq!(found["lines"], lines);
    assert_eq!(
        found["files"],
        json!([["notes.txt", null, ["unwrap", "last"]]])
    );
}

#[test]
fn files_change_only_where_edit_says() {
    let workspace = with_code();
    std::fs::create_dir(workspace.path("inner")).unwrap();
    let code = r"
const one = await ash.edit('../src/b.py', 'def f(x)', 'def g(x)');
const two = await Promise.all(['last', 'LAST'].map((old, n) =>
  ash.edit('../notes.txt', text => text.replace(old, ['LAST', 'end'][n]))));
await ash.edit('../notes.txt', text => text);
await ash.write('../new/status.json', { ok: true });
await ash.write('../new/empty.txt', '');
await ash.edit('../new/empty.txt', () => '');
return [one.added, one.removed, one.diff.includes('+def g(x)'), two.map(t => t.added), one.undo[0]];
";
    let edits = [
        "--edit",
        "src",
        "--edit",
        "notes.txt",
        "--edit",
        "new",
        "-C",
        "inner",
    ];
    let output = script(&workspace, &edits, code);
    assert_eq!(
        returned(&output),
        json!([1, 1, true, [1, 1], "aed"]),
        "{output:?}"
    );
    assert_eq!(workspace.text("notes.txt"), "unwrap\r\nend\r\n");
    assert_eq!(workspace.text("new/status.json"), "{\n  \"ok\": true\n}\n");
    assert!(workspace.text("src/b.py").starts_with("def g(x):\n"));
    let error = output.error.replace('\\', "/");
    assert!(
        error.contains("ash.edit has left ../notes.txt as it was"),
        "{error}"
    );
    assert!(error.contains(
        "[ash] changed: ../new/empty.txt +0 -0, ../new/status.json +3 -0, ../notes.txt +2 -2, "
    ));
    assert_eq!(workspace.text("new/empty.txt"), "");

    for (code, message) in [
        (
            "await ash.edit('src/b.py', 'no such text', 'x')",
            "not found",
        ),
        (
            "await ash.edit('src/b.py', text => {})",
            "has to return the new text, not undefined",
        ),
        (
            "await ash.edit('src/b.py', 5)",
            "use ash.edit(FILE, 'old', 'new')",
        ),
        ("await ash.write('src/b.py')", "there is nothing to write"),
        ("await ash.search('')", "the first argument is a pattern"),
        ("await ash.read('none.rs')", "cannot read 'none.rs'"),
        ("await ash.write('other.txt', 'x')", "--edit other.txt"),
    ] {
        let output = script(&workspace, &["--edit", "src"], code);
        assert_eq!(output.exit, 1, "{code}: {output:?}");
        assert!(output.error.contains(message), "{code}: {output:?}");
        assert!(
            output.error.contains("    at script:1:"),
            "{code}: {output:?}"
        );
    }
    assert!(!workspace.path("other.txt").exists());
}

#[test]
fn what_a_result_does_not_have_is_named() {
    let workspace = Workspace::posix();
    let code = r"
const r = await ash.run('aid out a');
console.log(r.ok, r.lines, r.output, r.output);
console.log((await ash.run(['aid', 'out', '{\x22a\x22: 1}'])).json.a, { ...r }.code);
";
    let output = script(&workspace, &[], code);
    assert_eq!(output.out, "true [\"a\"] undefined undefined\n1 0\n");
    assert_eq!(
        output
            .error
            .matches("has no `output`; it has code, stdout, ")
            .count(),
        1
    );
}

#[test]
fn a_script_is_changed_and_goes_on() {
    let workspace = with_code();
    let code = "await ash.run('aid note ran once');\n\
                await ash.edit('notes.txt', text => text + 'more\\n');\n\
                const r = await ash.run('aid out a');\nreturn r.nothing.length;";
    let output = script(&workspace, &["--edit", "notes.txt"], code);
    assert_eq!(output.exit, 1);
    let error = &output.error;
    assert!(
        error.contains("    at script:4:8: return r.nothing.length;\n"),
        "{error}"
    );
    let hint = "[ash] the script is kept; to change it and go on: ash eval 1 --fix 'OLD' 'NEW'; \
                finished calls are not made again\n";
    assert!(error.ends_with(hint), "{error}");

    let output = workspace.run(&["eval", "1", "--fix", "r.nothing.length", "r.lines"]);
    assert_eq!(returned(&output), json!(["a"]));
    assert!(
        output
            .error
            .contains("calls not made again, with the results of before: #1 to #")
    );
    assert_eq!(workspace.text("ran"), "once\n");
    assert_eq!(workspace.text("notes.txt"), "unwrap\r\nlast\r\nmore\r\n");

    let output = workspace.run(&[
        "eval", "--fix", "out a", "out b", "--fix", "r.lines", "r.ok",
    ]);
    assert_eq!(returned(&output), true);
    assert_eq!(workspace.text("ran"), "once\n");

    let output = workspace.run(&["eval", "2", "--fresh"]);
    assert_eq!(returned(&output), json!(["a"]));
    assert_eq!(workspace.text("ran"), "once\nonce\n");
    assert!(workspace.text("notes.txt").ends_with("more\r\nmore\r\n"));
    let json = workspace.run(&["eval", "--resume", "--json"]).json();
    assert_eq!(json["data"]["script"], 5, "{json}");
    assert_eq!(
        json["data"]["reused"].as_array().unwrap().len(),
        4,
        "{json}"
    );
}

#[test]
fn what_follows_a_new_call_is_done_again() {
    let workspace = Workspace::posix();
    let code = "const now = async () => (await ash.run({ shell: 'cat n' })).lines;\n\
                const before = await now();\nawait ash.run({ shell: 'echo 1 >> n' });\n\
                return [before, await now()];";
    workspace.put("n", "0\n");
    assert_eq!(
        returned(&script(&workspace, &[], code)),
        json!([["0"], ["0", "1"]])
    );
    let output = workspace.run(&["eval", "--fix", "echo 1", "echo 2"]);
    assert_eq!(
        returned(&output),
        json!([["0"], ["0", "1", "2"]]),
        "{output:?}"
    );
    let output = workspace.run(&["eval", "--resume"]);
    assert_eq!(
        returned(&output),
        json!([["0"], ["0", "1", "2"]]),
        "{output:?}"
    );
    assert_eq!(workspace.text("n"), "0\n1\n2\n");
}

#[test]
fn an_edit_that_was_not_allowed_and_a_time_limit_go_on() {
    let workspace = with_code();
    let code = "await ash.run('aid note ran once');\nawait ash.write('src/new.txt', 'a\\n');";
    let output = script(&workspace, &[], code);
    let hint = "[ash] to go on: ash eval 1 --resume --edit src";
    assert!(output.error.contains(hint), "{output:?}");
    assert!(!workspace.path("src/new.txt").exists());
    let output = workspace.run(&["eval", "1", "--resume", "--edit", "src"]);
    assert_eq!(output.exit, 0, "{output:?}");
    assert_eq!(
        (workspace.text("src/new.txt"), workspace.text("ran")),
        ("a\n".into(), "once\n".into())
    );

    let code = "await ash.run('aid note ran twice'); await ash.run('aid sleep 1500'); return 1;";
    let output = script(&workspace, &["--timeout", "1"], code);
    assert_eq!(output.exit, 124);
    assert!(
        output.error.contains("ash eval 3 --resume --timeout 10m"),
        "{output:?}"
    );
    let output = workspace.run(&["eval", "--resume", "--timeout", "20"]);
    assert_eq!(returned(&output), 1);
    assert_eq!(workspace.text("ran"), "once\ntwice\n");
}

#[test]
fn a_script_in_a_file_goes_on_after_a_change() {
    let workspace = Workspace::new();
    workspace.put("x.js", "await ash.run('aid note ran once');\nnull.x");
    let output = workspace.run(&["eval", "-f", "x.js"]);
    assert!(
        output.error.contains("ash eval -f x.js --resume"),
        "{output:?}"
    );
    workspace.put("x.js", "await ash.run('aid note ran once');\nreturn 1");
    assert_eq!(returned(&workspace.run(&["eval", "x.js", "--resume"])), 1);
    assert_eq!(workspace.text("ran"), "once\n");
    let output = workspace.run(&["eval", "--fix", "return 1", "return 2"]);
    assert_eq!(output.exit, 125);
    assert!(
        output.error.contains("is in a file: change it there"),
        "{output:?}"
    );
}

#[test]
fn a_change_that_does_not_fit_runs_nothing() {
    let workspace = Workspace::new();
    let none = workspace.run(&["eval", "--resume"]);
    assert!(none.error.contains("no script has run here"), "{none:?}");
    let code = "await ash.run('aid note ran once');\nreturn 'a' + 'a';";
    assert_eq!(returned(&script(&workspace, &[], code)), "aa");
    for (args, message) in [
        (
            &["eval", "--fix", "zzz", "b"][..],
            "'zzz' is not in script 1",
        ),
        (
            &["eval", "1", "--fix", "'a'", "b"],
            "''a'' is 2 times in script 1",
        ),
        (
            &["eval", "9", "--resume"],
            "has no script 9; the latest is 1",
        ),
        (
            &["eval", "return 1", "--resume"],
            "for an earlier script, by its number",
        ),
    ] {
        let output = workspace.run(args);
        assert_eq!(output.exit, 125, "{args:?}: {output:?}");
        assert!(output.error.contains(message), "{args:?}: {output:?}");
    }
    let patch = |text: &str| finish(workspace.command(&["eval", "1", "--patch"]), text);
    let output = patch("@@ replace\nno such line\n@@ with\nx\n");
    assert!(
        output.error.contains("the edits do not fit script 1"),
        "{output:?}"
    );
    assert!(!output.error.contains("retry"), "{output:?}");
    let output = patch("@@ replace\n'a' + 'a'\n@@ with\n'b'\n");
    assert_eq!(returned(&output), "b");
    assert_eq!(workspace.text("ran"), "once\n");
}

#[cfg(unix)]
#[test]
fn the_example_of_the_guide_works() {
    let guide = include_str!("../../ard/src/guide/ash.md");
    let (_, code) = guide.split_once("ash eval - <<'EOF'\n").unwrap();
    let (code, _) = code.split_once("\nEOF\n").unwrap();
    assert!(code.contains("'make test'"), "{code}");
    let code = code.replace("'make test'", "{ shell: 'cat log; exit $(cat code)' }");
    let workspace = Workspace::new();
    for name in ["api", "web"] {
        std::fs::create_dir_all(workspace.path("packages").join(name)).unwrap();
    }
    workspace.put("packages/api/log", "== 3 passed in 0.02s ==\n");
    workspace.put("packages/api/code", "0");
    let failure = "F                                                                        [100%]\n\
                   =================================== FAILURES ===================================\n\
                   ____________________________________ test_a ____________________________________\n\n\
                   \u{20}   def test_a():\n>       assert 1 == 2\nE       assert 1 == 2\n\n\
                   tests/test_a.py:7: AssertionError\n\
                   =========================== short test summary info ============================\n\
                   FAILED tests/test_a.py::test_a - assert 1 == 2\n1 failed in 0.02s\n";
    std::fs::create_dir(workspace.path("packages/web/tests")).unwrap();
    workspace.put("packages/web/tests/test_a.py", "\n".repeat(7));
    workspace.put("packages/web/log", failure);
    workspace.put("packages/web/code", "1");
    let long = "\n".repeat(90);
    workspace.put(
        "packages/api/a.ts",
        format!("export function parse() {{{long}}}\nfunction b() {{}}\n"),
    );
    let output = script(&workspace, &[], &code);
    assert_eq!(output.exit, 0, "{output:?}");
    let expected = "#2 packages/api exit 0 == 3 passed in 0.02s ==\n\
                    #3 packages/web exit 1 1 failed in 0.02s\n  tests/test_a.py::test_a\n  \
                    tests/test_a.py:7 E       assert 1 == 2\npackages/api/a.ts:1 parse\n";
    assert_eq!(output.out, expected);
}

#[test]
fn a_file_is_read_again_only_after_something_was_done() {
    let workspace = with_code();
    let code = "
for (const s of await ash.symbols('src')) await ash.read(s.file);
await Promise.all([1, 2, 3].map(() => ash.read('src/b.py:1')));
const before = await ash.read('notes.txt');
await ash.run({ shell: 'echo more>> notes.txt' });
const after = await ash.read('notes.txt');
await ash.write('notes.txt', 'new');
return [before, after.startsWith(before) && after.length > before.length, await ash.read('notes.txt')];
";
    let output = script(&workspace, &["--edit", "notes.txt", "--json"], code);
    let data: Value = serde_json::from_str(&output.out).unwrap();
    assert_eq!(
        data["data"]["result"],
        json!(["unwrap\nlast\n", true, "new\n"]),
        "{data}"
    );
}
