mod common;

use std::fs;
use std::path::Path;

use common::{ard, directory, json_error, text};
use serde_json::{Value, json};

fn parse(dir: &Path, args: &[&str]) -> Value {
    let args = [&["parse"], args].concat();
    let output = ard(&args).current_dir(dir).output().unwrap();
    assert_eq!(text(&output.stderr), "", "{args:?}");
    assert_eq!(output.status.code(), Some(0), "{args:?}");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].take()
}

fn without(file: &Value) -> String {
    let mut units: Vec<u16> = file["text"].as_str().unwrap().encode_utf16().collect();
    for range in file["no_code"].as_array().unwrap() {
        let at = |end: usize| range[end].as_u64().unwrap() as usize;
        let hidden = units[at(0)..at(1)].iter_mut();
        hidden
            .filter(|unit| **unit != 10)
            .for_each(|unit| *unit = 126);
    }
    String::from_utf16(&units).unwrap()
}

#[test]
fn comments_and_strings_are_told_from_code() {
    for (name, source, expected) in [
        (
            "a.py",
            "# é 😀\ndef f(a=\"b\"):\n    return f\"x{a + 'q'}y\"  # c\n",
            "~~~~~~\ndef f(a=~~~):\n    return ~~~{a + ~~~}~~  ~~~\n",
        ),
        (
            "b.ts",
            "type A = string; // c\nconst k = `a${x + \"b\"}c` + /r\"/.source;\n",
            "type A = string; ~~~~\nconst k = ~~${x + ~~~}~~ + ~~~~.source;\n",
        ),
        (
            "c.rs",
            "/// Doc\nfn a() { b\"x\"; r#\"y\"#; 'c'; /* d */ }\n",
            "~~~~~~~\nfn a() { ~~~~; ~~~~~~; ~~~; ~~~~~~~ }\n",
        ),
        (
            "d.go",
            "package a\r\nvar F = `a\r\nb` + string('c')\r\n",
            "package a\nvar F = ~~\n~~ + string(~~~)\n",
        ),
        (
            "e.sh",
            "f() { echo \"a $(ls 'x')\" # c\n}\n",
            "f() { echo ~~~$(ls ~~~)~ ~~~\n}\n",
        ),
        (
            "h.cs",
            "class C { string M(int x) { return $\"a{x + 1}b\" + 'c'; } }\n",
            "class C { string M(int x) { return ~~~{x + 1}~~ + ~~~; } }\n",
        ),
        (
            "i.rb",
            "def a(x) \"b #{x + 'q'} c\" end # c\n",
            "def a(x) ~~~#{x + ~~~}~~~ end ~~~\n",
        ),
        (
            "j.swift",
            "func a(_ x: Int) -> Int { x } // \"c\"\n",
            "func a(_ x: Int) -> Int { x } ~~~~~~\n",
        ),
        (
            "k.java",
            "class K { String m() { return \"a\" + 'b'; } }\n",
            "class K { String m() { return ~~~ + ~~~; } }\n",
        ),
        (
            "l.cpp",
            "int main() { return f(\"a\", 'b', R\"(c)\"); }\n",
            "int main() { return f(~~~, ~~~, ~~~~~~); }\n",
        ),
    ] {
        let dir = directory(&format!("parse_{}", name.replace('.', "_")));
        fs::write(dir.join(name), source).unwrap();
        let data = parse(&dir, &[name]);
        assert_eq!(without(&data["files"][0]), expected, "{name}");
    }
}

#[test]
fn every_symbol_has_its_place_and_its_parent() {
    let dir = directory("parse_symbols");
    let source = "/// Doc\n#[inline]\npub fn a() {\n    macro_rules! m { () => {} }\n}\n\
                  impl A { fn b() {} fn c() {} }\n#[cfg(test)]\nmod t { fn d() {} }\n";
    fs::write(dir.join("a.rs"), source).unwrap();
    let data = parse(&dir, &[]);
    let file = &data["files"][0];
    let shown = |symbol: &Value| {
        let at = |end: usize| symbol["code"][end].as_u64().unwrap() as usize;
        let code = &source[at(0)..at(1)];
        json!([
            symbol["name"],
            symbol["start"],
            symbol["line"],
            symbol["end"],
            symbol["parent"],
            symbol["test"],
            code.lines().next()
        ])
    };
    let found: Vec<Value> = file["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(shown)
        .collect();
    let expected = json!([
        ["a", 1, 3, 5, null, false, "pub fn a() {"],
        ["a::m", 4, 4, 4, 0, false, "macro_rules! m { () => {} }"],
        ["A", 6, 6, 6, null, false, "impl A { fn b() {} fn c() {} }"],
        ["A::b", 6, 6, 6, 2, false, "fn b() {}"],
        ["A::c", 6, 6, 6, 2, false, "fn c() {}"],
        ["t", 7, 8, 8, null, true, "mod t { fn d() {} }"],
        ["t::d", 8, 8, 8, 5, true, "fn d() {}"],
    ]);
    assert_eq!(json!(found), expected);
}

#[test]
fn files_are_chosen_and_never_cut() {
    let dir = directory("parse_files");
    for folder in ["src", "tests", "gen", "src/test"] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    fs::write(dir.join(".gitignore"), "gen/\n").unwrap();
    fs::write(dir.join("gen/a.py"), "x = 1\n").unwrap();
    fs::write(dir.join("src/long.py"), "value = 1\n".repeat(5000)).unwrap();
    fs::write(dir.join("src/a_test.go"), "package a\n").unwrap();
    fs::write(dir.join("src/test/A.java"), "class A {}\n").unwrap();
    fs::write(dir.join("src/notes.zzz"), "value\n").unwrap();
    fs::write(dir.join("src/data.bin"), b"\0\x01\x02").unwrap();
    fs::write(dir.join("tests/b.py"), "def t(): pass\n").unwrap();
    let listed = |args: &[&str]| {
        let data = parse(&dir, args);
        let files = data["files"].as_array().unwrap().iter();
        let shown = files.map(|file| {
            let path = file["path"].as_str().unwrap().replace('\\', "/");
            json!([path, file["test"]])
        });
        json!(shown.collect::<Vec<_>>())
    };
    let all = json!([
        ["src/a_test.go", true],
        ["src/long.py", false],
        ["src/notes.zzz", false],
        ["src/test/A.java", true],
        ["tests/b.py", true],
    ]);
    assert_eq!(listed(&[]), all);
    assert_eq!(listed(&["src", "tests"]), all);
    assert_eq!(listed(&["-g", "*.py", "-e", "^value"]), json!([all[1]]));
    assert_eq!(
        listed(&["--no-ignore", "gen"]),
        json!([["gen/a.py", false]])
    );
    let data = parse(&dir, &["--max-chars", "10", "src"]);
    assert_eq!(data["files"][1]["text"].as_str().unwrap().len(), 50_000);
    assert!(data["skipped"][0].as_str().unwrap().ends_with("data.bin"));

    let output = |args: &[&str]| ard(args).arg("--json").current_dir(&dir).output().unwrap();
    json_error(&output(&["parse", "src/data.bin"]), "binary");
    json_error(&output(&["parse", "none"]), "io");
    json_error(&output(&["parse", "-e", "("]), "usage");
    fs::write(dir.join("src/big.txt"), "x".repeat(33 << 20)).unwrap();
    let error = json_error(&output(&["parse", "src/big.txt"]), "usage");
    assert!(
        error.to_string().contains("33 MB, and 32 MB is the limit"),
        "{error}"
    );
}
