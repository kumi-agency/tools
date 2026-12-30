mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{ard, directory, text};
use serde_json::{Value, json};

const PEOPLE: &str = "\
id,name,paid,since,kind,note
1,\"Doe, Jane\",1.50,2024-01-02,new,\"two
lines\"
2,\"O\"\"Hara\",20,2024-03-01,old,
3,漢字,3.25,2023-12-31,new,NULL
4,Bo,,2024-02-02,new,x
5,Cy,7,2024-02-03,old,y
6,Di,8,2024-02-04,old,z
";

fn write(name: &str, content: impl AsRef<[u8]>) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = directory(&format!("table_{count}"));
    fs::write(dir.join(name), content).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> (String, String, Option<i32>) {
    let output = ard(args).current_dir(dir).output().unwrap();
    let [out, errors] = [&output.stdout, &output.stderr].map(|bytes| text(bytes).to_owned());
    (out, errors, output.status.code())
}

fn stdout(dir: &Path, args: &[&str]) -> String {
    let (out, errors, code) = run(dir, args);
    assert_eq!((errors.as_str(), code), ("", Some(0)), "{args:?}");
    out
}

fn run_json(dir: &Path, args: &[&str]) -> Value {
    let args = [args, &["--json"]].concat();
    serde_json::from_str(&run(dir, &args).0).unwrap()
}

fn header(name: &str, content: impl AsRef<[u8]>) -> String {
    let dir = write(name, content);
    let out = stdout(&dir, &["outline", name]);
    out.lines().next().unwrap().to_owned()
}

#[test]
fn an_outline_describes_the_columns() {
    let dir = write("a.csv", PEOPLE);
    assert_eq!(
        stdout(&dir, &["outline", "a.csv"]),
        "a.csv | 8 lines | 6 rows, 6 columns\n\
         1\tid | integer 1 to 6, unique\n\
         2\tname | text, unique\n\
         3\tpaid | number 1.50 to 20, 1 empty\n\
         4\tsince | date 2023-12-31 to 2024-03-01, unique\n\
         5\tkind | text: new | old\n\
         6\tnote | text, unique, 2 empty (NULL)\n\
         values of columns: ard symbol a.csv id name\n"
    );
    let json = run_json(&dir, &["outline", "a.csv"]);
    let data = &json["data"];
    assert_eq!(data["language"], "csv");
    assert_eq!(
        data["table"],
        json!({"rows": 6, "header": 1, "separator": "','", "uneven_rows": 0, "first_uneven": null})
    );
    assert_eq!(data["symbols"][1]["kind"], "column");
    assert_eq!(data["symbols"][1]["name"], "name");
}

#[test]
fn columns_are_printed_side_by_side() {
    let dir = write("a.csv", PEOPLE);
    assert_eq!(
        stdout(&dir, &["symbol", "a.csv", "ID", "note", "name"]),
        "a.csv | 6 rows | id, note, name\n\
         2\t1\ttwo\\nlines\tDoe, Jane\n\
         4\t2\t\tO\"Hara\n\
         5\t3\tNULL\t漢字\n\
         6\t4\tx\tBo\n\
         7\t5\ty\tCy\n\
         8\t6\tz\tDi\n"
    );
    let first = stdout(&dir, &["symbol", "a.csv", "id", "-N", "--max-chars", "4"]);
    assert_eq!(
        first,
        "a.csv | rows 1-2 of 6 | id | truncated\n1\n2\n--\n\
         next: ard symbol a.csv id --max-chars 4 -N --skip 2\n"
    );
    let rest = stdout(&dir, &["symbol", "a.csv", "id", "-N", "--skip", "4"]);
    assert_eq!(rest, "a.csv | rows 5-6 of 6 | id\n5\n6\n");
}

#[test]
fn rows_are_found_by_a_value_a_line_or_a_number() {
    let dir = write("a.csv", PEOPLE);
    assert_eq!(
        stdout(&dir, &["symbol", "a.csv", "kind=new", "name", "paid"]),
        "a.csv | 3 rows with kind=new | name, paid\n\
         2\tDoe, Jane\t1.50\n5\t漢字\t3.25\n6\tBo\t\n"
    );
    let two = stdout(&dir, &["symbol", "a.csv", "id=1", "id=6", "kind=old", "id"]);
    assert_eq!(two, "a.csv | 1 row with id=1 or 6, kind=old | id\n8\t6\n");
    let whole = "a.csv:2-3 | row\n\
         id: 1\nname: Doe, Jane\npaid: 1.50\nsince: 2024-01-02\nkind: new\nnote: two\\nlines\n";
    assert_eq!(stdout(&dir, &["symbol", "a.csv", "id=1"]), whole);
    assert_eq!(stdout(&dir, &["symbol", "a.csv", "[0]"]), whole);
    assert_eq!(stdout(&dir, &["symbol", "a.csv:3"]), whole);
    let bo = stdout(&dir, &["symbol", "a.csv:6"]);
    assert!(bo.ends_with("note: x\nempty: paid\n"), "{bo}");
    let json = run_json(&dir, &["symbol", "a.csv", "kind=old", "id"]);
    assert_eq!(json["data"]["columns"], json!(["id"]));
    assert_eq!(
        json["data"]["rows"][0],
        json!({"line": 4, "end": 4, "values": ["2"]})
    );
}

#[test]
fn what_is_not_there_is_an_error_that_helps() {
    let dir = write("a.csv", PEOPLE);
    let (out, errors, code) = run(&dir, &["symbol", "a.csv", "nmae"]);
    assert_eq!((out.as_str(), code), ("", Some(1)));
    assert_eq!(
        errors,
        "error: no column 'nmae' in 'a.csv'\nsimilar: name\nall columns: ard outline a.csv\n"
    );
    let (_, errors, code) = run(&dir, &["symbol", "a.csv", "id=9"]);
    assert_eq!(code, Some(1));
    assert_eq!(errors, "error: no row of 'a.csv' has id=9\n");
    let (_, _, code) = run(&dir, &["symbol", "a.csv:1"]);
    assert_eq!(code, Some(1), "the header is no row");
}

#[test]
fn separators_and_headers_are_recognised() {
    for (name, content, wanted) in [
        (
            "a.csv",
            "a;b\n1,5;x\n2,5;y\n",
            "2 rows, 2 columns, separated by ';'",
        ),
        (
            "a.csv",
            "a\tb\n1\tx, y\n2\tz, w\n",
            "2 rows, 2 columns, separated by tabs",
        ),
        (
            "a.tsv",
            "a\tb\n1\t\"x\n2\ty\n",
            "2 rows, 2 columns | partial: could not parse line 2",
        ),
        (
            "a.csv",
            "sep=|\na|b\n1|2\n",
            "1 row, 2 columns, header in line 2, separated by '|'",
        ),
        ("a.csv", "1,x\n2,y\n", "2 rows, 2 columns, no header"),
        ("a.csv", "x,y\nz,x\nw,v\n", "2 rows, 2 columns"),
        (
            "a.csv",
            "Country,2020,2021\nA,1,2\nB,3,4\n",
            "2 rows, 3 columns",
        ),
        (
            "a.csv",
            "Report\n\na,b,c\n1,2,3\n4,5,6\n",
            "2 rows, 3 columns, header in line 3",
        ),
        (
            "a.csv",
            "a,b\n1,2\n3\n4,5\n",
            "3 rows, 2 columns | 1 row with more or fewer fields, from line 3 on",
        ),
        ("a.csv", "a,b\r\n1,2\r\n", "1 row, 2 columns"),
        ("a.csv", "name\nx\ny\n", "2 rows, 1 column"),
        ("a.csv", "", "0 rows, 0 columns"),
        ("a.csv", "a,b\n", "0 rows, 2 columns"),
    ] {
        let header = header(name, content);
        let (_, told) = header.split_once(" | ").unwrap();
        let (_, told) = told.split_once(" | ").unwrap();
        assert_eq!(told, wanted, "{content:?}");
    }
}

#[test]
fn columns_without_a_name_go_by_their_number() {
    let dir = write("a.csv", "1,x,2\n3,y,4\n");
    assert_eq!(
        stdout(&dir, &["symbol", "a.csv", "c3", "c2=y"]),
        "a.csv | 1 row with c2=y | c3\n2\t4\n"
    );
}

#[test]
fn other_encodings_are_decoded() {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend("a,b\n1,é\n".encode_utf16().flat_map(u16::to_le_bytes));
    let dir = write("a.csv", bytes);
    assert_eq!(
        stdout(&dir, &["symbol", "a.csv", "b"]),
        "a.csv | 1 row | b | utf-16le\n2\té\n"
    );
}

#[test]
fn values_that_may_be_secret_are_not_shown() {
    let rows = "a,hunter2,7\n".repeat(20);
    let dir = write("a.csv", format!("user,Password,api_key\n{rows}"));
    let out = stdout(&dir, &["outline", "a.csv"]);
    assert!(out.contains("1\tuser | text: a\n2\tPassword | text\n3\tapi_key | integer\n"));
}

#[test]
fn a_series_of_columns_takes_one_line() {
    let names: Vec<String> = (1..=70).map(|day| format!("day{day}")).collect();
    let values = vec!["5"; 70].join(",");
    let dir = write("a.csv", format!("id,{}\nx,{values}\n", names.join(",")));
    let out = stdout(&dir, &["outline", "a.csv"]);
    assert!(
        out.contains("\n2-71\tday1 … day70 | 70 columns, the first: integer 5\n"),
        "{out}"
    );
}

#[test]
fn long_values_are_cut_with_a_way_to_all_of_them() {
    let long = "w".repeat(1000);
    let dir = write("a.csv", format!("id,a,b\n1,{long},x\n2,s,y\n"));
    let out = stdout(&dir, &["symbol", "a.csv", "a", "b"]);
    assert!(
        out.contains("...") && out.contains("\tx\n3\ts\ty\n"),
        "{out}"
    );
    assert!(
        out.ends_with("values cut in 1 row; the first one whole: ard symbol a.csv:2\n"),
        "{out}"
    );
    let row = stdout(&dir, &["symbol", "a.csv:2"]);
    assert!(
        row.ends_with("next: ard symbol a.csv:2 --max-chars 12000 --max-line-len 1003\n"),
        "{row}"
    );
    let whole = ["symbol", "a.csv:2", "--max-line-len", "1003"];
    assert!(stdout(&dir, &whole).contains(&format!("a: {long}\n")));
}

#[test]
fn a_search_shows_whole_rows() {
    let dir = write("a.csv", PEOPLE);
    assert_eq!(
        stdout(&dir, &["search", "lines", "a.csv", "-W"]),
        "1 match in 1 file\na.csv\n2\t1,\"Doe, Jane\",1.50,2024-01-02,new,\"two\n3:\tlines\"\n"
    );
    let first = stdout(&dir, &["a.csv", "--max-chars", "60"]);
    assert!(first.ends_with("outline: ard outline a.csv\n"), "{first}");
}
