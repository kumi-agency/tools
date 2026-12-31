mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{ard, directory, text};

fn write(name: &str, content: &str) -> PathBuf {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = directory(&format!("formats_{count}"));
    fs::write(dir.join(name), content).unwrap();
    dir
}

fn stdout(dir: &Path, args: &[&str]) -> String {
    let output = ard(args).current_dir(dir).output().unwrap();
    assert_eq!((text(&output.stderr), output.status.code()), ("", Some(0)));
    text(&output.stdout).to_owned()
}

fn outline(name: &str, content: &str) -> String {
    stdout(&write(name, content), &["outline", name])
}

#[test]
fn protobuf_has_messages_with_their_fields_and_services() {
    let content = r#"syntax = "proto3";
package app.v1;
import "a;{.proto";

// A person.
message User {
  option (x.y) = { key: "}" };
  reserved 4, 5;
  string name = 1 [(rule) = { min: 1 }];
  map<string, int32> tags = 2;
  oneof contact { string mail = 3; Phone phone = 6; }
  enum State { STATE_NONE = 0; STATE_ON = 1; } /* { */
  message Phone { string number = 1; }
}

service Users {
  // Finds one.
  rpc Get(GetRequest) returns (User) {
    option (http) = { get: "/v1/{name=users/*}" };
  }
  rpc Watch (stream GetRequest)
      returns (stream User);
}

extend google.protobuf.FieldOptions { optional string rule = 50000; }
message Old { repeated group Item = 1 { required int32 id = 2; } }
"#;
    assert_eq!(
        outline("a.proto", content),
        "a.proto | 26 lines | 9 symbols\n\
         5-14\tmessage User | 4 fields: name, tags, mail, phone\n\
         12\t  enum User::State | 2 values: STATE_NONE, STATE_ON\n\
         13\t  message User::Phone | 1 field: number\n\
         16-23\tservice Users\n\
         17-20\t  rpc Users::Get | (GetRequest) returns (User)\n\
         21-22\t  rpc Users::Watch | (stream GetRequest) returns (stream User)\n\
         25\textension google::protobuf::FieldOptions | 1 field: rule\n\
         26\tmessage Old | 1 field: Item\n\
         26\t  message Old::Item | 1 field: id\n"
    );
}

#[test]
fn graphql_has_types_and_the_fields_that_can_be_asked_for() {
    let content = r#"schema { query: Root }

"""
A type { of
"""
type User implements Node & Named @key(fields: "id") {
  id: ID!
  "Their type: Name"
  name(short: Boolean = true): String @deprecated(reason: "no")
}

type Root {
  user(
    "Which one"
    id: ID!
    first: Int
  ): User
  "All"
  users: [User!]!
}

enum State { ON, OFF @deprecated }
union Any = | User
  | Root
scalar Date
directive @key(fields: String!) on OBJECT
extend type User { age: Int }

query GetUser($id: ID!) { user(id: $id) { ...Parts } }
fragment Parts on User { id }
"#;
    assert_eq!(
        outline("a.graphql", content),
        "a.graphql | 30 lines | 12 symbols\n\
         1\tschema schema | 1 field: query\n\
         3-10\ttype User | implements Node & Named @key(fields: \"id\") | 2 fields: id, name\n\
         12-20\ttype Root | 2 fields\n\
         13-17\t  field Root::user | (id: ID!, first: Int): User\n\
         18-19\t  field Root::users | [User!]!\n\
         22\tenum State | 2 values: ON, OFF\n\
         23-24\tunion Any | User | Root\n\
         25\tscalar Date\n\
         26\tdirective key | (fields: String!) on OBJECT\n\
         27\textension User | 1 field: age\n\
         29\tquery GetUser | ($id: ID!)\n\
         30\tfragment Parts | on User\n"
    );
}

const TERRAFORM: &str = r#"terraform {
  required_version = ">= 1.0"
}

variable "region" {
  type        = string
  description = "Where it runs"
}
variable "password" {
  default = "hunter2 }"
}

locals {
  name = "a-${var.region}-${lower("}")}"
  tags = {
    Name = local.name
  }
}

# The network.
resource "aws_vpc" "this" {
  cidr = var.cidr
  dynamic "rule" {
    for_each = [1]
    content {}
  }
  user_data = <<-EOF
    resource "no" "no" {
  EOF
}

data "aws_ami" "x" {}
module "vpc" {
  source = "./vpc"
}
provider "aws" {
  alias = "east"
}
output "id" { value = aws_vpc.this.id }
moved {
  from = aws_vpc.a
  to   = aws_vpc.this
}
"#;

#[test]
fn terraform_is_named_as_in_references_and_values_stay_out() {
    assert_eq!(
        outline("main.tf", TERRAFORM),
        "main.tf | 43 lines | 11 symbols\n\
         1-3\tterraform | 1 key: required_version\n\
         5-8\tvar::region | string, required | Where it runs\n\
         9-11\tvar::password\n\
         14\tlocal::name\n\
         15-17\tlocal::tags\n\
         20-30\tresource aws_vpc::this | 3 keys: cidr, rule, user_data\n\
         32\tdata::aws_ami::x | 0 keys\n\
         33-35\tmodule::vpc | from ./vpc\n\
         36-38\tprovider::aws | alias east | 1 key: alias\n\
         39\toutput::id | aws_vpc.this.id\n\
         40-43\tmoved | from aws_vpc.a to aws_vpc.this\n"
    );
    assert_eq!(
        outline("b.tf", "output \"x\" {\n  value = \"hunter2\"\n}\n"),
        "b.tf | 3 lines | 1 symbol\n1-3\toutput::x\n"
    );
    assert_eq!(
        outline("a.tfvars", "region = \"x\"\nzones = [\n  \"a\",\n]\n"),
        "a.tfvars | 4 lines | 2 symbols\n1\tvariable region\n2-4\tvariable zones\n"
    );
    assert_eq!(
        outline(
            "a.hcl",
            "job \"web\" {\n  group \"g\" {\n    count = 1\n  }\n}\n"
        ),
        "a.hcl | 5 lines | 2 symbols\n\
         1-5\tjob::web | 1 key: group\n\
         2-4\t  job::web::group::g | 1 key: count\n"
    );
}

#[test]
fn a_reference_finds_its_block_in_a_directory() {
    let dir = write("main.tf", TERRAFORM);
    let first = |name: &str| {
        let out = stdout(&dir, &["symbol", name]);
        out.lines().next().unwrap().to_owned()
    };
    assert_eq!(first("var.region"), "main.tf:5-8 | variable var::region");
    assert_eq!(first("local.tags"), "main.tf:15-17 | variable local::tags");
    assert_eq!(
        first("aws_vpc.this"),
        "main.tf:20-30 | resource aws_vpc::this"
    );
    assert_eq!(
        first("data.aws_ami.x"),
        "main.tf:32 | data data::aws_ami::x"
    );
    fs::write(dir.join("a.py"), "def region():\n    pass\n").unwrap();
    let out = stdout(&dir, &["symbol", "region"]);
    assert!(out.starts_with("a.py:1-2 | function region\n"), "{out}");
    assert!(
        out.ends_with("see also: main.tf:5-8 variable\n"),
        "code comes first: {out}"
    );
}

#[test]
fn a_dockerfile_has_stages_and_what_is_run() {
    let content = "# escape=\\\n\
        ARG GO=1.22\n\n\
        # Builds it.\n\
        FROM --platform=linux/amd64 golang:${GO} AS build\n\
        ENV TOKEN=secret\n\
        RUN apt-get update && \\\n    # a comment\n    apt-get install \\\n      git \\\n      make\n\
        RUN <<EOF\nFROM nothing\necho 1\necho 2\nEOF\n\n\
        from alpine@sha256:0123\n\
        COPY --from=build /a /a\n\
        ENTRYPOINT [\"/a\"]\n";
    let expected = "Dockerfile | 20 lines | 6 symbols\n\
         1-2\tvariable GO\n\
         4-16\tstage build | from golang:${GO} | 3 steps\n\
         7-11\t  step | RUN apt-get update && apt-get install git make\n\
         12-16\t  step | RUN <<EOF\n\
         18-20\tstage 1 | from alpine | 2 steps\n\
         20\t  step | ENTRYPOINT [\"/a\"]\n";
    assert_eq!(outline("Dockerfile", content), expected);
    let other = outline("Dockerfile.dev", content);
    assert_eq!(other, expected.replace("Dockerfile |", "Dockerfile.dev |"));
    let dir = write("Dockerfile", content);
    let stage = stdout(&dir, &["symbol", "Dockerfile", "build"]);
    assert!(stage.starts_with("Dockerfile:4-16 | stage build\n"));
}

#[test]
fn a_makefile_has_targets_with_what_they_need() {
    let content = "# How to build.\n\
        CC ?= gcc\n\
        export FLAGS := -O2 \\\n  -g \\\n\n\
        .PHONY: all clean\n\
        all: build $(patsubst %.c,%.o,$(SRC)) ## Everything\n\n\
        ifeq ($(CC),gcc)\nCC = cc\nendif\n\
        # Compiles.\n\
        build test: a.o | dir\n\t$(CC) -o a a.o\n\n\tx: y\n\
        %.o: %.c\n\t$(CC) -c $<\n\
        build: FLAGS = -g\n\
        define script\nnot: a target\nendef\n";
    assert_eq!(
        outline("Makefile", content),
        "Makefile | 22 lines | 7 symbols\n\
         1-2\tvariable CC\n\
         3-4\tvariable FLAGS\n\
         7\ttarget all | build $(patsubst %.c,%.o,$(SRC)) ## Everything\n\
         12-16\ttarget build | a.o | dir\n\
         12-16\ttarget test | a.o | dir\n\
         17-18\ttarget %.o | %.c\n\
         20-22\tmacro script\n"
    );
}

const POM: &str = r#"<?xml version="1.0"?>
<!DOCTYPE project [ <!ENTITY a "b"> ]>
<project xmlns="x">
  <!-- <hidden/> -->
  <version>1.0</version>
  <dependencies>
    <dependency>
      <artifactId>junit</artifactId>
      <version>4</version>
    </dependency>
    <dependency>
      <artifactId>mockito</artifactId>
      <note><![CDATA[</dependency>]]></note>
    </dependency>
  </dependencies>
  <build>
    <plugin id="a>b" />
    <other/>
    <plugin id="c"/>
  </build>
</project>
"#;

#[test]
fn xml_has_elements_with_their_names() {
    assert_eq!(
        outline("pom.xml", POM),
        "pom.xml | 21 lines | 6 parts\n\
         3-21\tproject | 3 elements: version, dependencies, build\n\
         4-5\tversion\n\
         6-15\tdependencies | 2 elements\n\
         7-10\t  dependency[0] junit | 2 elements: artifactId, version\n\
         11-14\t  dependency[1] mockito | 2 elements: artifactId, note\n\
         16-20\tbuild | 3 elements: 2 plugin, other\n"
    );
}

#[test]
fn an_element_is_found_by_its_path_or_its_name() {
    let dir = write("pom.xml", POM);
    let found = |name: &str| {
        let out = stdout(&dir, &["symbol", "pom.xml", name]);
        out.lines().next().unwrap().to_owned()
    };
    let second = "pom.xml:11-14 | element dependencies::dependency[1]";
    assert_eq!(found("mockito"), second);
    assert_eq!(found("dependency[1]"), second);
    assert_eq!(found("dependencies.mockito"), second);
    let version = "pom.xml:9 | element dependencies::dependency[0]::version";
    assert_eq!(found("junit.version"), version);
    let own = "pom.xml:4-5 | element version";
    assert_eq!(found("version"), own);
    assert_eq!(found("project.version"), own);
    assert_eq!(found("project"), "pom.xml:3-21 | element project");
    let strings = "<resources>\n<string name=\"app_name\">A</string>\n</resources>\n";
    let dir = write("strings.xml", strings);
    let out = stdout(&dir, &["symbol", "strings.xml", "app_name"]);
    assert!(out.contains("2\t<string name=\"app_name\">A</string>\n"));
}

#[test]
fn a_plist_goes_by_its_keys() {
    let content = "<plist version=\"1.0\">\n<dict>\n\
        <key>Name</key>\n<string>a</string>\n\
        <key>Modes</key>\n<array>\n<string>x</string>\n<string>y</string>\n</array>\n\
        </dict>\n</plist>\n";
    let dir = write("Info.plist", content);
    assert_eq!(
        stdout(&dir, &["symbol", "Info.plist", "Modes", "-N"]),
        "Info.plist:5-9 | element dict::Modes\n\
         <key>Modes</key>\n<array>\n<string>x</string>\n<string>y</string>\n</array>\n"
    );
}

#[test]
fn what_is_broken_is_told_and_the_rest_still_read() {
    let first = |name, content| outline(name, content).lines().next().unwrap().to_owned();
    let cases = [
        ("a.xml", "<a>\n<b>\n</a>\n", 3),
        ("b.xml", "{\"no\": 1}\n", 1),
        ("a.proto", "message A {\n string a = 1;\n", 1),
        ("a.tf", "a = 1\nb = \"x\nc = 2\n", 2),
        ("a.graphql", "type A { a: Int }\n)\n", 2),
        ("a.mk", "define X\na\n", 1),
    ];
    for (name, content, line) in cases {
        let header = first(name, content);
        let note = format!("partial: could not parse line {line}");
        assert!(header.contains(&note), "{name}: {header}");
    }
}

#[test]
fn names_without_an_extension_are_files_only_if_they_exist() {
    let dir = write("a.py", "class Makefile:\n    pass\n");
    let out = stdout(&dir, &["symbol", "Makefile"]);
    assert!(out.starts_with("a.py:1-2 | class Makefile\n"), "{out}");
}
