mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::repo::{Repo, jj_state, state};
use common::{aho, directory, json_error, printed, real, text};
use serde_json::{Value, json};

struct Project {
    repo: Repo,
    state: PathBuf,
}

const SOURCE: &str = "\
use std::fs;

/// Opens a file.
fn open_file(path: &str) -> u32 {
    let mut tries = 0;
    while tries < 3 {
        tries += 1;
    }
    tries
}

struct Reader;

impl Reader {
    fn close(&self) {
        let lock = 1;
        drop(lock);
    }
}

fn last() {}
";

fn project(test: &str) -> Project {
    let repo = Repo::git(&format!("note_{test}"));
    repo.write("src/a.rs", SOURCE);
    Project::of(repo, test)
}

impl Project {
    fn of(repo: Repo, test: &str) -> Self {
        Self {
            repo,
            state: directory(&format!("note_{test}_state")).join("ard"),
        }
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = aho(args);
        self.repo.isolate(&mut command);
        command
            .current_dir(dir)
            .env("ARD_STATE_DIR", &self.state)
            .env("ASH_SESSION", "one");
        command
    }

    fn call(&self, args: &[&str]) -> Output {
        self.command(&self.repo.root, args).output().unwrap()
    }

    fn run(&self, args: &[&str]) -> String {
        printed(&self.call(args), args)
    }

    fn json(&self, args: &[&str]) -> Value {
        let json = self.run(&[args, &["--json"]].concat());
        let json: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            (&json["schema"], &json["ok"], &json["command"]),
            (&json!(1), &json!(true), &json!(args[0]))
        );
        json
    }

    fn only(&self) -> Value {
        let mut list = self.json(&["notes"]);
        assert_eq!(list["data"]["total"], 1, "{list}");
        list["data"]["notes"][0].take()
    }

    fn found(&self) -> (String, Option<u64>, Option<u64>) {
        let note = self.only();
        let state = note["state"].as_str().unwrap().to_owned();
        (state, note["start"].as_u64(), note["end"].as_u64())
    }

    fn edit(&self, from: &str, to: &str) {
        let path = self.repo.root.join("src/a.rs");
        let old = fs::read_to_string(&path).unwrap();
        assert!(old.contains(from), "{from}");
        fs::write(path, old.replacen(from, to, 1)).unwrap();
    }

    fn fails(&self, args: &[&str], code: &str, message: &str) {
        let json = json_error(&self.call(&[args, &["--json"]].concat()), code);
        let found = json["error"]["message"].as_str().unwrap();
        assert!(found.contains(message), "{found}");
    }
}

fn at(state: &str, start: u64, end: u64) -> (String, Option<u64>, Option<u64>) {
    (state.to_owned(), Some(start), Some(end))
}

fn nowhere(state: &str) -> (String, Option<u64>, Option<u64>) {
    (state.to_owned(), None, None)
}

#[test]
fn a_symbol_is_followed_until_its_text_changes() {
    let project = project("symbol");
    let noted = project.run(&["add", "note", "src/a.rs", "open_file", "tries 3 times"]);
    assert_eq!(noted, "noted n1 | src/a.rs:3-10 function open_file\n");
    assert_eq!(project.found(), at("same", 3, 10));

    project.edit("use std::fs;\n", &"// a line\n".repeat(10));
    assert_eq!(project.found(), at("moved", 12, 19));
    let list = project.run(&["notes"]);
    assert_eq!(
        list,
        "1 note | 1 moved | session one (env)\n\
         n1 src/a.rs:12-19 function open_file | moved from 3-10 | tries 3 times\n"
    );

    project.edit("tries < 3", "tries < 5");
    assert_eq!(project.found(), at("changed", 12, 19));
    let list = project.run(&["notes"]);
    let line = "n1 src/a.rs:12-19 function open_file | changed, so outdated | tries 3 times | \
                aho show n1\n";
    assert!(list.ends_with(line), "{list}");
    let shown = project.run(&["show", "n1"]);
    let (_, changes) = shown.split_once("changes since then:\n").unwrap();
    assert_eq!(
        changes,
        "@@\n12\t/// Opens a file.\n13\tfn open_file(path: &str) -> u32 {\n\
         14\t    let mut tries = 0;\n6-\t    while tries < 3 {\n15+\t    while tries < 5 {\n\
         16\t        tries += 1;\n17\t    }\n18\t    tries\n"
    );

    project.edit("tries < 5", "tries < 3");
    assert_eq!(project.found(), at("moved", 12, 19));

    project.edit("fn open_file", "fn open_files");
    assert_eq!(project.found(), nowhere("missing"));
    let shown = project.run(&["show", "n1"]);
    assert!(shown.contains("missing, so outdated: no function 'open_file' in it"));
    assert!(shown.contains("6-\t    while tries < 3 {\n"), "{shown}");

    fs::remove_file(project.repo.root.join("src/a.rs")).unwrap();
    let note = project.only();
    assert_eq!(
        (&note["state"], &note["reason"]),
        (&json!("missing"), &json!("no such file"))
    );
    project.run(&["show", "n1"]);
}

#[test]
fn a_changed_line_break_is_no_change_of_the_text() {
    let project = project("line_breaks");
    project.run(&["add", "note", "src/a.rs", "open_file", "x"]);
    project.repo.write("src/a.rs", SOURCE.replace('\n', "\r\n"));
    assert_eq!(project.found(), at("same", 3, 10));
}

#[test]
fn a_section_and_a_part_of_data_can_have_notes() {
    let project = project("section");
    project.repo.write(
        "a.md",
        "# A\n\n## S1 One\n\nx\n\n## S5 Five\n\n4 connections\n",
    );
    project
        .repo
        .write("a.json", "{\n  \"a\": {\n    \"b\": [1,\n 2]\n  }\n}\n");
    project.run(&["add", "note", "a.md", "S5", "read only"]);
    project.run(&["add", "note", "a.json", "a.b", "two"]);
    let list = project.json(&["notes"]);
    let notes = &list["data"]["notes"];
    assert_eq!(
        (&notes[0]["symbol"], &notes[0]["start"]),
        (&json!("a::b"), &json!(3))
    );
    assert_eq!(notes[1]["symbol"], "S5 Five");
    assert_eq!(
        (&notes[1]["kind"], &notes[1]["start"]),
        (&json!("section"), &json!(7))
    );
    project.repo.write(
        "a.md",
        "# A\n\n## S5 Five\n\n4 connections\n\n## S1 One\n\nx\n",
    );
    let list = project.json(&["notes", "a.md"]);
    let note = &list["data"]["notes"][0];
    assert_eq!(
        (&note["state"], &note["start"]),
        (&json!("moved"), &json!(3)),
        "{note}"
    );
}

#[test]
fn lines_are_followed_and_have_their_symbol() {
    let project = project("lines");
    let noted = project.run(&["add", "note", "src/a.rs:16-17", "holds the lock"]);
    assert_eq!(
        noted,
        "noted n1 | src/a.rs:16-17 lines in method Reader::close\n"
    );
    let note = project.only();
    assert_eq!(
        (&note["target"], &note["kind"], &note["symbol"]),
        (&json!("lines"), &json!("method"), &json!("Reader::close"))
    );
    project.edit("use std::fs;", "use std::fs;\nuse std::io;");
    assert_eq!(project.found(), at("moved", 17, 18));
    project.edit("fn close(&self) {", "fn close(&self) {\n        let x = 2;");
    assert_eq!(project.found(), at("moved", 18, 19));
    project.edit("let lock = 1;", "let lock = 2;");
    assert_eq!(project.found().0, "changed");
    let shown = project.run(&["show", "n1"]);
    let (_, changes) = shown.split_once("which are most like it:\n").unwrap();
    assert_eq!(
        changes,
        "@@\n16-\t        let lock = 1;\n18+\t        let lock = 2;\n19\t        drop(lock);\n"
    );
}

#[test]
fn text_that_is_in_several_places_is_not_guessed() {
    let project = project("copies");
    let source = |first: &str, second: &str, end: &str| {
        format!(
            "fn a() {{\n    {first}\n    go();\n}}\n\nfn b() {{\n    {second}\n    go();\n}}\n{end}"
        )
    };
    let write = |text: String| project.repo.write("src/a.rs", text);
    write(source("one();", "two();", ""));
    project.run(&["add", "note", "src/a.rs:8", "goes"]);
    assert_eq!(project.found(), at("same", 8, 8));
    write(source("one();", "two();", "fn c() {\n    go();\n}\n"));
    assert_eq!(project.found(), at("same", 8, 8));
    write("\n".to_owned() + &source("one();", "two();", "fn c() {\n    go();\n}\n"));
    assert_eq!(project.found(), at("moved", 9, 9));
    write("\n".to_owned() + &source("one();", "2;", "fn c() {\n    go();\n}\n"));
    assert_eq!(project.found(), at("moved", 9, 9));
    write("\n".to_owned() + &source("one();", "go();", "fn c() {\n    go();\n}\n"));
    assert_eq!(project.found(), nowhere("changed"));
    let reason = project.only()["reason"].as_str().unwrap().to_owned();
    assert_eq!(reason, "the same text is in 2 places");
    write(
        "\n".to_owned() + &source("one();", "2;", "").replace("2;\n    go();", "2;\n    stop();"),
    );
    assert_eq!(project.found().0, "changed");
}

#[test]
fn one_of_several_symbols_with_a_name_is_told_apart() {
    let project = project("overloads");
    let class = |bodies: &[&str]| {
        let methods = bodies
            .iter()
            .map(|body| format!("    void go() {{\n        {body}\n    }}\n"));
        format!("class A {{\n{}}}\n", methods.collect::<String>())
    };
    let write = |bodies: &[&str]| project.repo.write("A.java", class(bodies));
    write(&["one();", "two();"]);
    let output = project.call(&["add", "note", "A.java", "go", "it's second"]);
    assert_eq!(output.status.code(), Some(3));
    let errors = text(&output.stderr);
    let quoted = match cfg!(windows) {
        true => "\"it's second\"",
        false => "'it'\\''s second'",
    };
    let command = &format!("select one: aho add note A.java go --line 2 {quoted}");
    assert!(errors.contains(command), "{errors}");
    project.run(&["add", "note", "A.java", "go", "second", "--line", "6"]);
    write(&["zero();", "one();", "two();"]);
    assert_eq!(project.found(), at("moved", 8, 10));
    write(&["one();", "2;"]);
    assert_eq!(project.found(), at("changed", 5, 7));
    write(&["one();"]);
    assert_eq!(project.found(), nowhere("missing"));
    write(&["1;", "2;", "3;"]);
    assert_eq!(project.found(), nowhere("changed"));
    project.run(&["show", "n1"]);
}

#[test]
fn a_second_note_is_added_and_only_a_named_one_replaced() {
    let project = project("replace");
    project.run(&["add", "note", "src/a.rs", "open_file", "first"]);
    project.run(&["add", "note", "src/a.rs", "open_file", "second"]);
    let texts = || {
        let list = project.json(&["notes"]);
        let notes = list["data"]["notes"].as_array().unwrap().iter();
        let notes = notes.map(|note| {
            let of = |key: &str| note[key].as_str().unwrap().to_owned();
            (of("id"), of("text"), of("state"))
        });
        notes.collect::<Vec<_>>()
    };
    let entry = |id: &str, text: &str, state: &str| (id.into(), text.into(), state.into());
    assert_eq!(
        texts(),
        [entry("n1", "first", "same"), entry("n2", "second", "same")]
    );
    project.edit("tries < 3", "tries < 5");
    project.run(&["add", "--replace", "n1", "third"]);
    assert_eq!(
        texts(),
        [
            entry("n1", "third", "same"),
            entry("n2", "second", "changed")
        ]
    );
    project.run(&["add", "--replace", "n1", "src/a.rs", "last", "fourth"]);
    assert_eq!(
        texts(),
        [
            entry("n1", "fourth", "same"),
            entry("n2", "second", "changed")
        ]
    );

    project.edit("fn open_file", "fn open");
    project.fails(
        &["add", "--replace", "n2", "x"],
        "usage",
        "it is not certain what n2 is about now: no function 'open_file'",
    );
    project.run(&["rm", "n1"]);
    let output = project.call(&["rm", "n2", "n1"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).starts_with("error: there is no note n1;"));
    assert_eq!(texts(), [entry("n2", "second", "missing")]);
    assert_eq!(project.run(&["rm", "n2"]), "removed n2\n");
    assert_eq!(project.run(&["notes"]), "no notes | session one (env)\n");
    project.run(&["add", "note", "src/a.rs", "last", "new"]);
    assert_eq!(texts(), [entry("n3", "new", "same")]);
}

#[test]
fn sessions_see_their_own_notes_unless_others_are_named() {
    let project = project("sessions");
    project.run(&["add", "note", "src/a.rs", "last", "of one"]);
    let args = [
        "add",
        "note",
        "src/a.rs",
        "last",
        "of two",
        "--session",
        "two",
    ];
    let added = project.json(&args);
    assert_eq!(added["data"]["session"], "two");
    assert_eq!(added["data"]["session_source"], "option");
    let texts = |args: &[&str]| {
        let list = project.json(&[&["notes"], args].concat());
        let notes = list["data"]["notes"].as_array().unwrap().iter();
        let texts: Vec<String> = notes
            .map(|note| note["text"].as_str().unwrap().into())
            .collect();
        (
            texts,
            list["data"]["session_source"].clone(),
            list["data"]["sessions"].clone(),
        )
    };
    assert_eq!(
        texts(&[]),
        (vec!["of one".into()], json!("env"), json!(["one"]))
    );
    assert_eq!(
        texts(&["--session", "two"]),
        (vec!["of two".into()], json!("option"), json!(["two"]))
    );
    assert_eq!(
        texts(&["--session", "one", "--session", "two"]),
        (
            vec!["of one".into(), "of two".into()],
            json!("option"),
            json!(["one", "two"])
        )
    );
    let list = project.run(&["notes", "--session", "one", "--session", "two"]);
    assert!(
        list.starts_with("2 notes | 2 same | sessions one, two\n"),
        "{list}"
    );
    assert!(list.contains("| same | session two | of two\n"), "{list}");
    assert!(project.run(&["show", "n2"]).contains("of two"));
    for args in [&["rm", "n2"][..], &["add", "--replace", "n2", "x"]] {
        project.fails(args, "usage", "n2 is a note of session 'two'");
    }
    project.run(&["rm", "n2", "--session", "two"]);
    project.fails(
        &["notes", "--session", "../x"],
        "usage",
        "invalid value '../x' for --session",
    );
}

#[test]
fn the_session_is_that_of_ash_and_says_where_it_is_from() {
    let project = project("session_source");
    fs::create_dir_all(project.repo.root.join("src/deep")).unwrap();
    let session = |dir: &str, vars: &[(&str, &str)]| {
        let mut command = project.command(&project.repo.root.join(dir), &["notes", "--json"]);
        command.env_remove("ASH_SESSION");
        command.envs(vars.iter().copied());
        let list: Value = serde_json::from_slice(&command.output().unwrap().stdout).unwrap();
        let of = |key: &str| list["data"][key].as_str().unwrap().to_owned();
        (of("session"), of("session_source"))
    };
    let host = ("CLAUDE_CODE_SESSION_ID", "0b1c-22");
    let expected = |id: &str, source: &str| (id.to_owned(), source.to_owned());
    assert_eq!(
        session("", &[host, ("ASH_SESSION", "x")]),
        expected("x", "env")
    );
    assert_eq!(session("", &[host]), expected("claude-0b1c-22", "claude"));
    let of_repo = session("src", &[]);
    assert_eq!(of_repo.1, "repo");
    assert_eq!(session("src/deep", &[]), of_repo);
    let git = project.repo.root.join(".git");
    fs::rename(&git, project.repo.root.join(".jj")).unwrap();
    assert_eq!(session("src", &[]), of_repo);
    assert_eq!(session("src/deep", &[]), of_repo);
}

#[test]
fn several_notes_are_written_together_or_not_at_all() {
    let project = project("lines_of_json");
    let add = |input: &str, args: &[&str]| {
        let args = [&["add", "-"], args].concat();
        let mut command = project.command(&project.repo.root, &args);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let good = "{\"path\":\"src/a.rs\",\"symbol\":\"open_file\",\"text\":\"a\"}\n\n\
                {\"path\":\"src/a.rs:16\",\"text\":\"b\"}\n\
                {\"path\":\"src/a.rs\",\"start\":16,\"end\":17,\"text\":\"c\"}\n";
    let output = add(good, &[]);
    assert_eq!(
        printed(&output, &[]),
        "noted n1 | src/a.rs:3-10 function open_file\n\
         noted n2 | src/a.rs:16 lines in method Reader::close\n\
         noted n3 | src/a.rs:16-17 lines in method Reader::close\n"
    );
    for (bad, message) in [
        (
            "{\"path\":\"src/a.rs\",\"symbol\":\"no\",\"text\":\"d\"}",
            "line 5, so nothing was noted: no symbol 'no'",
        ),
        (
            "{\"path\":\"src/a.rs\",\"txt\":\"d\"}",
            "line 5, so nothing was noted: it is no entry or note: unknown field `txt`",
        ),
        (
            "{\"path\":\"src/a.rs\",\"text\":\"last\"}",
            "the text is missing after 'src/a.rs' and 'last'",
        ),
        ("nothing", "line 5, so nothing was noted: it does not start"),
    ] {
        let output = add(&(good.to_owned() + bad), &[]);
        assert_ne!(output.status.code(), Some(0));
        let errors = text(&output.stderr);
        assert!(errors.contains(message), "{errors}");
    }
    assert_eq!(project.json(&["notes"])["data"]["total"], 3);
    let replaced = add("{\"replace\":\"n2\",\"text\":\"new\"}", &[]);
    assert!(printed(&replaced, &[]).starts_with("noted n2 |"));
    assert_eq!(project.json(&["notes"])["data"]["total"], 3);
    json_error(&add("", &["--json"]), "usage");
}

#[test]
fn a_note_without_a_place_is_about_the_whole_file() {
    let project = project("file");
    let noted = project.run(&["add", "note", "src/a.rs", "the only place that opens files"]);
    assert_eq!(noted, "noted n1 | src/a.rs the file\n");
    let line = |state: &str| {
        format!("\nn1 src/a.rs the file | {state} | the only place that opens files\n")
    };
    let list = project.run(&["notes"]);
    assert!(list.ends_with(&line("same")), "{list}");
    project.edit("tries < 3", "tries < 5");
    let list = project.run(&["notes"]);
    assert!(
        list.ends_with(&line("the file has changed since")),
        "{list}"
    );
    let all = project.run(&[]);
    assert!(
        all.contains("\nnote n1 src/a.rs: the only place that opens files\n"),
        "{all}"
    );
    let shown = project.run(&["show", "n1"]);
    assert!(shown.contains("+\t    while tries < 5 {\n"), "{shown}");
    let note = project.only();
    assert_eq!(
        (&note["is_of_file"], &note["state"]),
        (&json!(true), &json!("changed"))
    );

    project.run(&["add", "--replace", "n1", "one of two"]);
    let list = project.run(&["notes"]);
    assert!(
        list.contains("n1 src/a.rs the file | same | one of two\n"),
        "{list}"
    );
    fs::write(project.repo.root.join("src/a.rs"), "").unwrap();
    let list = project.run(&["notes"]);
    assert!(list.contains(" | the file has changed since | "), "{list}");
    project.fails(&["add", "note", "src/a.rs", "x y"], "usage", "is empty");
    fs::remove_file(project.repo.root.join("src/a.rs")).unwrap();
    let list = project.run(&["notes"]);
    assert!(list.contains("| missing, so outdated: no such file | one of two | aho show n1\n"));
}

#[test]
fn what_cannot_be_noted_is_refused() {
    let project = project("refused");
    let write = |name: &str, text: &[u8]| project.repo.write(name, text);
    let long = "字".repeat(301);
    project.fails(
        &["add", "note", "src/a.rs", "last", &long],
        "usage",
        "has 301 characters",
    );
    project.run(&["add", "note", "src/a.rs", "last", &long[3..]]);
    let whole = &project.only()["text"];
    assert_eq!(whole.as_str().unwrap().chars().count(), 300);
    assert!(
        project.run(&["notes"]).contains(&long[3..]),
        "never cut short"
    );
    for name in [".env", ".env.local", "id_rsa", "deploy/key.pem"] {
        write(name, b"KEY=1\n");
        project.fails(
            &["add", "note", &format!("{name}:1"), "x"],
            "usage",
            "is a file for secrets",
        );
    }
    #[cfg(unix)]
    {
        let link = project.repo.root.join("plain.txt");
        std::os::unix::fs::symlink(".env", link).unwrap();
        project.fails(
            &["add", "note", "plain.txt:1", "x"],
            "usage",
            "is a file for secrets",
        );
    }
    write("a.bin", b"\0\x01\x02");
    write("a.ipynb", b"{\"cells\":[]}");
    project.fails(&["add", "note", "a.bin:1", "x"], "binary", "a.bin");
    project.fails(&["add", "note", "a.ipynb:1", "x"], "usage", "is a notebook");
    project.fails(
        &["add", "note", "src/a.rs", "open_file"],
        "usage",
        "the text is missing after 'src/a.rs' and 'open_file'",
    );
    project.fails(
        &["add", "note", "src/a.rs:5-2", "x"],
        "usage",
        "lines count from 1",
    );
    project.fails(
        &["add", "note", "src/a.rs:1,3", "x"],
        "usage",
        "one range of lines",
    );
    project.fails(
        &["add", "note", "src/a.rs:3", "last", "x"],
        "usage",
        "either lines or a name",
    );
    project.fails(
        &["add", "note", "src/a.rs", "last", " "],
        "usage",
        "is empty",
    );
    project.fails(
        &["add", "note", "src/a.rs", "last"],
        "usage",
        "the text is missing after",
    );
    project.fails(
        &["add", "note", "src/a.rs", "last", "two", "words"],
        "usage",
        "one text in quotes",
    );
    let dashed = ["add", "note", "src/a.rs", "last", "-1 is none"];
    project.fails(
        &dashed,
        "usage",
        "put '--' before a text that starts with '-'",
    );
    project.fails(&["add", "note", "none.rs:3", "x"], "io", "none.rs");
    project.fails(&["add", "note", "src:3", "x"], "io", "src");
    project.fails(
        &["show", "last"],
        "usage",
        "'last' is no number of an entry",
    );
    assert_eq!(project.json(&["notes"])["data"]["total"], 1);
}

#[test]
fn a_long_list_goes_on_with_the_next_command() {
    let project = project("pages");
    let functions = |changed: usize| {
        let one = |n: usize| {
            format!(
                "fn f{n}() {{\n    {}\n}}\n",
                if n < changed { n + 100 } else { n }
            )
        };
        (0..30).map(one).collect::<String>()
    };
    project.repo.write("b.rs", functions(0));
    for n in 0..30 {
        project.run(&[
            "add",
            "note",
            "b.rs",
            &format!("f{n}"),
            &format!("text {n}"),
        ]);
    }
    project.repo.write("b.rs", functions(4));
    let mut args = vec!["notes".to_owned(), "--max-chars".into(), "600".into()];
    let mut states = Vec::new();
    let mut pages = 0;
    loop {
        let given: Vec<&str> = args.iter().map(String::as_str).collect();
        let list = project.json(&given);
        let as_text = project.run(&given);
        assert!(as_text.chars().count() < 800, "{as_text}");
        assert_eq!(list["data"]["total"], 30);
        assert_eq!(list["data"]["counts"]["changed"], 4);
        let notes = list["data"]["notes"].as_array().unwrap();
        states.extend(
            notes
                .iter()
                .map(|note| note["state"].as_str().unwrap().to_owned()),
        );
        pages += 1;
        assert_eq!(list["truncated"], !list["next"].is_null());
        assert_eq!(
            as_text.contains("\nnext: aho notes --skip "),
            list["truncated"] == true
        );
        let Some(next) = list["next"].as_array() else {
            break;
        };
        assert_eq!(next[..2], [json!("aho"), json!("notes")]);
        args = next[1..]
            .iter()
            .map(|arg| arg.as_str().unwrap().into())
            .collect();
    }
    assert!(pages > 2);
    let expected = [vec!["same"; 26], vec!["changed"; 4]].concat();
    assert_eq!(states, expected);
    assert_eq!(
        project.json(&["notes", "--max-chars", "1"])["data"]["notes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn long_changes_and_long_lines_go_on_with_the_next_command() {
    let project = project("long_changes");
    let function = |word: &str| {
        let lines = (0..80).map(|n| format!("    {word}({n});\n"));
        format!("fn f() {{\n{}}}\n", lines.collect::<String>())
    };
    project.repo.write("b.rs", function("old"));
    project.run(&["add", "note", "b.rs", "f", "x"]);
    project.repo.write("b.rs", function("new"));
    let mut args = vec![
        "show".to_owned(),
        "n1".into(),
        "--max-chars".into(),
        "500".into(),
    ];
    let mut lines = Vec::new();
    loop {
        let given: Vec<&str> = args.iter().map(String::as_str).collect();
        let shown = project.json(&given);
        for hunk in shown["data"]["diff"]["hunks"].as_array().unwrap() {
            lines.extend(hunk["lines"].as_array().unwrap().clone());
        }
        let Some(next) = shown["next"].as_array() else {
            break;
        };
        args = next[1..]
            .iter()
            .map(|arg| arg.as_str().unwrap().into())
            .collect();
    }
    assert_eq!(lines.len(), 162);

    let line = |end: &str| format!("{}{end}\n", "x".repeat(2000));
    project.repo.write("c.txt", line("a"));
    project.run(&["add", "note", "c.txt:1", "y"]);
    project.repo.write("c.txt", line("b"));
    let shown = project.run(&["show", "n2"]);
    assert!(shown.contains("cut line: aho show n2 --col 1\n"), "{shown}");
    let shown = project.run(&["show", "n2", "--col", "1"]);
    assert!(shown.contains("xxxa\n"), "{shown}");
}

#[test]
fn a_text_that_is_too_long_has_only_its_fingerprint() {
    let project = project("too_long");
    let function = |first: usize| {
        let lines = (first..5000).map(|n| format!("    call({n});\n"));
        format!("fn f() {{\n{}}}\n", lines.collect::<String>())
    };
    project.repo.write("b.rs", function(0));
    let noted = project.run(&["add", "note", "b.rs", "f", "x"]);
    assert!(
        noted.contains("too long to keep, so changes in it cannot be shown"),
        "{noted}"
    );
    project.repo.write("b.rs", "\n".to_owned() + &function(0));
    assert_eq!(project.found(), at("moved", 2, 5003));
    assert_eq!(project.only()["recorded"]["has_text"], false);
    project.repo.write("b.rs", function(1));
    assert_eq!(project.found().0, "changed");
    let shown = project.run(&["show", "n1"]);
    assert!(
        shown.contains("the old text was too long to keep"),
        "{shown}"
    );
}

#[test]
fn notes_are_kept_apart_and_closed_to_others() {
    let project = project("apart");
    project.repo.run("git", &["add", "."]);
    project
        .repo
        .run("git", &["commit", "--quiet", "-m", "Start"]);
    let before = state(&project.repo.root);
    project.run(&["notes"]);
    assert!(!project.state.exists());
    project.run(&["add", "note", "src/a.rs", "last", "x"]);
    let notes = state(&project.state);
    for args in [&["notes"][..], &["show", "n1"], &["notes", "--json"]] {
        project.run(args);
    }
    assert_eq!(state(&project.state), notes);
    assert_eq!(state(&project.repo.root), before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for folder in ["", "notes", "notes/one"] {
            assert_eq!(mode(&project.state.join(folder)), 0o700, "{folder}");
        }
        for (path, ..) in &notes {
            assert_eq!(mode(path), 0o600, "{}", path.display());
        }
        let folder = project.state.join("notes");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        project.run(&["add", "note", "src/a.rs", "last", "y"]);
        assert_eq!(mode(&folder), 0o700);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).unwrap();
        project.fails(&["notes"], "io", "not a folder that only you can change");
    }
}

#[test]
fn notes_expire_and_a_broken_one_hides_no_other() {
    let project = project("expire");
    for text in ["a", "b", "c"] {
        project.run(&["add", "note", "src/a.rs", "last", text]);
    }
    let file = |id: &str| project.state.join(format!("notes/one/{id}.json"));
    let mut note: Value = serde_json::from_slice(&fs::read(file("n1")).unwrap()).unwrap();
    let kept = note["expires"].as_u64().unwrap() - note["updated"].as_u64().unwrap();
    assert_eq!(kept, 30 * 24 * 60 * 60);
    note["expires"] = json!(1_000_000);
    fs::write(file("n1"), note.to_string()).unwrap();
    assert_eq!(project.json(&["notes"])["data"]["total"], 2);
    assert_eq!(project.call(&["show", "n1"]).status.code(), Some(1));
    assert!(file("n1").exists(), "a list changes nothing");
    fs::remove_file(project.state.join("notes/swept")).unwrap();
    project.run(&["add", "note", "src/a.rs", "last", "d"]);
    assert!(!file("n1").exists());

    fs::write(file("n2"), "{").unwrap();
    let output = project.call(&["notes"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stdout).contains("| same | c\n"));
    assert!(text(&output.stderr).contains("n2.json' cannot be read"));
    let output = project.call(&["notes", "--json"]);
    let list: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        (&list["ok"], &list["data"]["total"]),
        (&json!(false), &json!(2))
    );
    fs::remove_file(project.state.join("notes/next")).unwrap();
    assert!(
        project
            .run(&["add", "note", "src/a.rs", "last", "e"])
            .starts_with("noted n5 ")
    );
}

#[test]
fn no_note_is_lost_if_many_are_written_at_once() {
    let project = project("many");
    std::thread::scope(|scope| {
        for writer in 0..10 {
            let project = &project;
            scope.spawn(move || {
                for n in 0..20 {
                    let text = format!("{writer}.{n}");
                    project.run(&["add", "note", "src/a.rs", "last", &text]);
                }
            });
        }
    });
    let list = project.json(&["notes", "--max-chars", "1000000"]);
    let notes = list["data"]["notes"].as_array().unwrap();
    let of = |key: &str| {
        let mut found: Vec<&str> = notes
            .iter()
            .map(|note| note[key].as_str().unwrap())
            .collect();
        found.sort_unstable();
        found.dedup();
        found.len()
    };
    assert_eq!((notes.len(), of("id"), of("text")), (200, 200, 200));
}

#[test]
fn notes_can_be_checked_in_another_worktree() {
    let project = project("worktree");
    let git = |args: &[&str]| project.repo.run("git", args);
    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", "Start"]);
    let other = directory("note_worktree_other").join("tree");
    git(&["worktree", "add", "--quiet", other.to_str().unwrap()]);
    let web = Repo::git("note_worktree_web");
    web.write("b.rs", "fn b() {}\n");
    project.run(&["add", "note", "src/a.rs", "open_file", "x"]);
    project.run(&[
        "add",
        "note",
        web.root.join("b.rs").to_str().unwrap(),
        "b",
        "of web",
    ]);
    fs::write(other.join("src/a.rs"), SOURCE.replace("< 3", "< 5")).unwrap();

    let list = project.json(&["notes", "--root", other.join("src").to_str().unwrap()]);
    let data = &list["data"];
    assert_eq!(
        (&data["total"], &data["other_repositories"]),
        (&json!(1), &json!(1))
    );
    let note = &data["notes"][0];
    assert_eq!(
        (&note["state"], &note["path"]),
        (&json!("changed"), &json!("src/a.rs"))
    );
    assert_eq!(Path::new(note["root"].as_str().unwrap()), real(&other));
    let recorded = Path::new(note["recorded"]["root"].as_str().unwrap());
    assert_eq!(recorded, real(&project.repo.root));
    let shown = project.run(&["show", "n1", "--root", other.to_str().unwrap()]);
    assert!(shown.contains("+\t    while tries < 5 {\n"), "{shown}");

    let in_other = |args: &[&str]| printed(&project.command(&other, args).output().unwrap(), args);
    let list = in_other(&["notes", "src/a.rs"]);
    let (_, command) = list
        .split_once("1 note from another worktree, checked here: aho ")
        .unwrap();
    let args: Vec<&str> = command.split_whitespace().collect();
    let args: Vec<&str> = args.iter().map(|arg| arg.trim_matches('"')).collect();
    let list = in_other(&args);
    assert!(
        list.contains("n1 src/a.rs:3-10 function open_file | changed"),
        "{list}"
    );

    let args = ["add", "note", "src/a.rs", "open_file", "of the other"];
    in_other(&args);
    git(&["worktree", "remove", "--force", other.to_str().unwrap()]);
    let list = project.run(&["notes"]);
    let gone = "missing, so outdated: its directory is gone; --root DIR looks in another worktree";
    assert!(list.contains(gone), "{list}");
    let list = project.run(&["notes", "--root", "."]);
    assert!(
        list.contains("n3 src/a.rs:3-10 function open_file | changed, so outdated"),
        "{list}"
    );
}

#[test]
fn a_workspace_of_jj_is_left_alone() {
    let Some(repo) = Repo::jj("note_jj/main", "--no-colocate") else {
        return;
    };
    repo.write("src/a.rs", SOURCE);
    let project = Project::of(repo, "jj");
    let other = project.repo.root.with_file_name("other");
    let _ = fs::remove_dir_all(&other);
    project.repo.run("jj", &["commit", "-m", "Start"]);
    project.repo.run(
        "jj",
        &["workspace", "add", other.to_str().unwrap(), "-r", "@"],
    );
    fs::create_dir_all(other.join("src/deep")).unwrap();
    let before = jj_state(&project.repo);
    assert!(!other.join(".git").exists());
    let call = |dir: &str, args: &[&str]| {
        let mut command = project.command(&other.join(dir), args);
        command.env_remove("ASH_SESSION");
        printed(&command.output().unwrap(), args)
    };
    call("src", &["add", "note", "a.rs", "open_file", "x"]);
    let list = call("src/deep", &["notes"]);
    assert!(
        list.contains("n1 ../a.rs:3-10 function open_file | same | x\n"),
        "{list}"
    );
    assert!(list.contains("(repo)\n"), "{list}");
    fs::write(other.join("src/a.rs"), SOURCE.replace("< 3", "< 5")).unwrap();
    assert!(call("", &["notes"]).contains("| changed, so outdated |"));
    let list = call(
        "",
        &["notes", "--root", project.repo.root.to_str().unwrap()],
    );
    assert!(list.contains("| same | x\n"), "{list}");
    assert_eq!(jj_state(&project.repo), before);
}

#[test]
fn paths_choose_notes_and_names_stand_for_directories() {
    let project = project("paths");
    project.repo.write("src/net/b.rs", "fn b() {}\n");
    project.repo.write("src/netting.rs", "fn c() {}\n");
    for (path, name) in [
        ("src/a.rs", "last"),
        ("src/net/b.rs", "b"),
        ("src/netting.rs", "c"),
    ] {
        project.run(&["add", "note", path, name, name]);
    }
    let count = |args: &[&str]| project.json(&[&["notes"], args].concat())["data"]["total"].clone();
    assert_eq!(count(&["src/net"]), 1);
    assert_eq!(count(&["src/a.rs", "src/net"]), 2);
    assert_eq!(count(&["."]), 3);
    assert_eq!(count(&["src/none.rs"]), 0);
    fs::remove_file(project.repo.root.join("src/net/b.rs")).unwrap();
    assert_eq!(count(&["src/net/b.rs"]), 1);

    let elsewhere = directory("note_paths_elsewhere");
    let root = project.repo.root.to_str().unwrap();
    let quoted = match cfg!(windows) {
        true => format!("\"{root}\""),
        false => root.to_owned(),
    };
    let call_of = |mut command: Command, args: &[&str]| {
        command
            .current_dir(&elsewhere)
            .env("ARD_STATE_DIR", &project.state);
        command
            .env("ASH_SESSION", "one")
            .env("TMPDIR", &elsewhere)
            .env("TEMP", &elsewhere);
        printed(&command.env("TMP", &elsewhere).output().unwrap(), args)
    };
    let call = |args: &[&str]| call_of(aho(args), args);
    let bind = ["bind", "main", root];
    let mut ard = Command::new("ard");
    ard.args(bind);
    call_of(ard, &bind);
    let noted = call(&["add", "note", "@main/src/a.rs", "open_file", "y"]);
    assert!(
        noted
            .replace('\\', "/")
            .contains("src/a.rs:3-10 function open_file"),
        "{noted}"
    );
    let list = call(&["-C", root, "notes", "src/a.rs", "--max-chars", "1"]);
    assert!(
        list.contains("n4 src/a.rs:3-10 function open_file | same | y\n"),
        "{list}"
    );
    assert!(
        list.contains(&format!("next: aho -C {quoted} notes src/a.rs --skip 1")),
        "{list}"
    );
    assert_eq!(call(&["notes", "@main/src/a.rs"]).lines().count(), 3);
}
