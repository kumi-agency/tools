mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{ard, directory, text};
use serde_json::Value;

const SCHEMA: &str = r#"-- Accounts of people.
CREATE TABLE IF NOT EXISTS app."users" (
    id bigint PRIMARY KEY,
    "key" text, -- not a (constraint
    note text DEFAULT 'a; b''s (',
    price numeric(10, 2),
    CONSTRAINT one UNIQUE (id, note)
);

SET search_path = app;
DROP TABLE IF EXISTS old;
DROP TABLE older;

CREATE UNIQUE INDEX CONCURRENTLY users_key ON app.users ("key") WHERE note <> ';';
CREATE TYPE app.mood AS ENUM ('sad', 'ok');

CREATE OR REPLACE FUNCTION app.touch(a int, b text DEFAULT 'x')
RETURNS trigger LANGUAGE plpgsql AS $body$
BEGIN
    UPDATE app.users SET note = 'x;';
    CREATE TABLE hidden (id int);
    RETURN NEW;
END;
$body$;

CREATE VIEW app.recent AS
WITH last AS (
    SELECT * FROM app.users
), first (id) AS (SELECT 1)
SELECT extract(day FROM now()) FROM last JOIN app.orders o ON true;

ALTER TABLE ONLY app.users ADD COLUMN age int;
INSERT INTO app.users (id, note) VALUES (1, '('), (2, 'b');
INSERT INTO app.users VALUES (3, ')');
COPY app.orders (id) FROM stdin;
1
2;
\.

SELECT 1;
"#;

fn write(name: &str, content: &str) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = directory(&format!("sql_{count}"));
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

fn outline(content: &str) -> String {
    let dir = write("a.sql", content);
    let out = stdout(&dir, &["outline", "a.sql"]);
    let (_, entries) = out.split_once('\n').unwrap();
    entries.to_owned()
}

#[test]
fn an_outline_gives_what_a_schema_defines() {
    let dir = write("a.sql", SCHEMA);
    assert_eq!(
        stdout(&dir, &["outline", "a.sql"]),
        "a.sql | 40 lines | 12 symbols\n\
         1-8\ttable app::users | 4 columns: id, key, note, price\n\
         10-12\tstatements | SET, 2 DROP TABLE\n\
         14\tindex users_key | ON app.users (\"key\") WHERE note <> ';'\n\
         15\ttype app::mood | AS ENUM ('sad', 'ok')\n\
         17-24\tfunction app::touch | (a int, b text DEFAULT 'x') RETURNS trigger\n\
         26-30\tview app::recent | from app.users, app.orders\n\
         27-29\t  cte app::recent::last\n\
         29\t  cte app::recent::first\n\
         32\talter app::users | ADD COLUMN age int\n\
         33-34\trows app::users | 3 rows\n\
         35-38\trows app::orders | 2 rows\n\
         40\tstatement | SELECT 1\n"
    );
}

#[test]
fn a_name_finds_its_definition_in_any_case_and_what_changes_it() {
    let dir = write("a.sql", SCHEMA);
    let table = stdout(&dir, &["symbol", "a.sql", "USERS"]);
    assert!(table.starts_with("a.sql:1-8 | table app::users\n1\t-- Accounts"));
    assert!(
        table.ends_with("8\t);\nsee also: a.sql:32 alter, a.sql:33-34 rows\n"),
        "{table}"
    );
    let cte = stdout(&dir, &["symbol", "a.sql", "recent.last", "-N"]);
    assert!(cte.starts_with("a.sql:27-29 | cte app::recent::last\n"));
    assert_eq!(
        stdout(&dir, &["symbol", "a.sql:19"]).lines().next(),
        Some("a.sql:17-24 | function app::touch")
    );
}

#[test]
fn a_directory_of_migrations_is_searched() {
    let dir = write("001.sql", "create table Users (id int);\n");
    fs::write(dir.join("002.sql"), "ALTER TABLE users ADD age int;\n").unwrap();
    assert_eq!(
        stdout(&dir, &["symbol", "users"]),
        "001.sql:1 | table Users\n\
         1\tcreate table Users (id int);\n\
         see also: 002.sql:1 alter\n"
    );
    assert_eq!(
        stdout(&dir, &["outline"]),
        ". | 2 files, 2 lines\n001.sql 1 | Users\n002.sql 1 | users\n"
    );
    fs::write(dir.join("a.py"), "class users:\n    pass\n").unwrap();
    assert_eq!(
        stdout(&dir, &["symbol", "users"]),
        "a.py:1-2 | class users\n\
         1\tclass users:\n\
         2\t    pass\n\
         see also: 001.sql:1 table, 002.sql:1 alter\n",
        "code comes first"
    );
}

#[test]
fn a_dump_of_mysql_is_read() {
    let dump = "\
/*!40101 SET NAMES utf8 */;
DROP TABLE IF EXISTS `a b`;
/*!40101 SET character_set_client = utf8 */;
CREATE TABLE `a b` (
  `id` int NOT NULL, # one
  `it``s` enum('x','y\\'),(') DEFAULT 'x',
  /*!50705 `geo` geometry,*/
  PRIMARY KEY (`id`),
  KEY `k` (`id`)
) ENGINE=InnoDB;
INSERT INTO `a b` VALUES (1,'it\\'s; ('),(2,'y');
DELIMITER ;;
/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`localhost`*/ /*!50003 TRIGGER `t` BEFORE INSERT ON `a b` FOR EACH ROW BEGIN
  SET NEW.id = 1;
  IF NEW.id THEN SET @a = 1; END IF;
END */;;
CREATE PROCEDURE p(IN a int)
BEGIN
  SELECT CASE a WHEN 1 THEN 2 END;
  DELETE FROM `a b`;
END ;;
DELIMITER ;
CREATE VIEW v AS SELECT 1 FROM `x`.`y`;
";
    assert_eq!(
        outline(dump),
        "1-3\tstatements | 2 SET, DROP TABLE\n\
         4-10\ttable a b | 3 columns: id, it`s, geo\n\
         11\trows a b | 2 rows\n\
         13-16\ttrigger t | BEFORE INSERT ON `a b` FOR EACH ROW\n\
         17-21\tprocedure p | (IN a int)\n\
         23\tview v | from x.y\n"
    );
}

#[test]
fn a_script_of_sql_server_needs_no_semicolons() {
    let script = "\
USE [shop]
GO
CREATE TABLE [dbo].[Order Items](
  [Id] [int] IDENTITY(1,1) NOT NULL,
  [Key] nvarchar(10)
)
CREATE INDEX i ON [dbo].[Order Items]([Id])
GO
IF NOT EXISTS (SELECT 1 FROM sys.tables)
BEGIN
CREATE TABLE dbo.Later (id int)
END
GO
CREATE PROC dbo.Load @a int AS
SELECT 1;
DELETE FROM #tmp;
GO
INSERT [dbo].[Order Items] ([Id]) VALUES (1)
GO
INSERT [dbo].[Order Items] ([Id]) VALUES (2)
GO
";
    assert_eq!(
        outline(script),
        "1\tstatement | USE [shop]\n\
         3-6\ttable dbo::Order Items | 2 columns: Id, Key\n\
         7\tindex i | ON [dbo].[Order Items]([Id])\n\
         9-10\tstatement | IF NOT EXISTS (SELECT 1 FROM sys.tables) BEGIN\n\
         11\ttable dbo::Later | 1 column: id\n\
         14-16\tprocedure dbo::Load | @a int\n\
         18-20\trows dbo::Order Items | 2 rows\n"
    );
}

#[test]
fn a_package_of_oracle_lists_its_routines() {
    let package = "\
create or replace package body shop as
  g_max constant number := 3;

  -- Adds one.
  function add(a number) return number is
    function inner(b number) return number is begin return b; end;
  begin
    if a > 1 then return 2; end if;
    return a + 1;
  end add;

  procedure clear;

  procedure clear is
  begin
    begin null; end;
  end;
end shop;
/
create table t (id number(1));
";
    assert_eq!(
        outline(package),
        "1-18\tpackage shop\n\
         4-10\t  function shop::add | (a number) return number\n\
         12\t  procedure shop::clear\n\
         14-17\t  procedure shop::clear\n\
         20\ttable t | 1 column: id\n"
    );
    let dir = write("a.pkb", package);
    let clear = stdout(&dir, &["symbol", "a.pkb", "clear"]);
    assert!(clear.starts_with("a.pkb:14-17 | procedure shop::clear\n"));
}

#[test]
fn queries_are_told_by_their_name_and_their_tables() {
    let queries = "\
-- name: GetUser :one
SELECT * FROM users u, teams WHERE id IN (SELECT id FROM app.members);

-- name: drop-user
DELETE FROM users;

UPDATE users SET a = 1;
";
    assert_eq!(
        outline(queries),
        "1-2\tquery GetUser | SELECT from users, teams, app.members\n\
         4-5\tquery drop-user | DELETE from users\n\
         7\tquery | UPDATE from users\n"
    );
    let model = "\
{{ config(materialized='table') }}
{# with x as ( #}
with orders as (
    select * from {{ ref('stg_orders') }}
)
select * from orders
{% if is_incremental() %} where 1 = 1 {% endif %}
";
    assert_eq!(
        outline(model),
        "1-7\tquery | SELECT from {{ ref('stg_orders') }}\n3-5\t  cte orders\n"
    );
}

#[test]
fn values_stay_out_of_statements() {
    let out = outline("CREATE ROLE a PASSWORD 'hunter2';\n");
    assert_eq!(out, "1\tstatement | CREATE ROLE a PASSWORD '…'\n");
    let out = outline(
        "DO $$ BEGIN\nCREATE TYPE mood AS ENUM ('a');\nEXCEPTION WHEN others THEN null;\nEND $$;\n",
    );
    assert_eq!(
        out,
        "1\tstatement | DO $$ BEGIN\n2\ttype mood | AS ENUM ('a')\n"
    );
}

#[test]
fn errors_are_named_and_hide_only_their_own_statement() {
    let dir = write(
        "a.sql",
        "CREATE TABLE a (id int;\nCREATE TABLE b (id int);\nSELECT 'open;\nCREATE TABLE c (id int);\n",
    );
    let out = stdout(&dir, &["outline", "a.sql"]);
    assert!(
        out.starts_with("a.sql | 4 lines | 4 symbols | partial: could not parse lines 1, 3\n"),
        "{out}"
    );
    assert!(out.contains("2\ttable b | 1 column: id\n") && out.contains("4\ttable c"));
}

#[test]
fn json_and_diff_name_the_symbols() {
    let dir = write("a.sql", SCHEMA);
    let output = ard(&["outline", "a.sql", "--json"]);
    let output = { output }.current_dir(&dir).output().unwrap();
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let data = &json["data"];
    assert_eq!(data["language"], "sql");
    assert_eq!(data["symbols"][0]["kind"], "table");
    assert_eq!(data["symbols"][0]["name"], "app::users");
    assert_eq!(data["symbols"][6]["depth"], 1);
}
