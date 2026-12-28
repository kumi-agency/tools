use std::ops::Range;
use std::path::Path;

use ard::language::Language;
use tree_sitter::{Node, Parser, Tree};

const NOT_ABOUT_CODE: [&str; 14] = [
    "#!",
    "//!",
    "/*!",
    "//go:build",
    "// +build",
    "// @ts-",
    "// MARK:",
    "// swift-tools-version",
    "#region",
    "// region",
    "//region",
    "# region",
    "# -*-",
    "# frozen_string_literal",
];
const ABOUT_THE_FILE: [&str; 6] = ["copyright", "license", "licence", "spdx", "eslint", "@file"];

#[derive(Debug)]
pub struct Code<'a> {
    pub language: Language,
    text: &'a str,
    tree: Tree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub range: Range<usize>,
    pub names: Vec<String>,
    pub module: Option<Range<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Code,
    String,
    Documentation,
}

fn is_import(kind: &str) -> bool {
    matches!(
        kind,
        "extern_crate_declaration"
            | "future_import_statement"
            | "import_declaration"
            | "import_from_statement"
            | "import_header"
            | "import_statement"
            | "preproc_include"
            | "use_declaration"
            | "using_declaration"
            | "using_directive"
    )
}

fn is_name(node: &Node) -> bool {
    node.child_count() == 0
        && matches!(
            node.kind(),
            "constant"
                | "identifier"
                | "namespace_identifier"
                | "package_identifier"
                | "shorthand_property_identifier"
                | "shorthand_property_identifier_pattern"
                | "simple_identifier"
                | "type_identifier"
        )
}

fn is_member(node: &Node) -> bool {
    node.child_count() == 0
        && matches!(
            node.kind(),
            "field_identifier" | "private_property_identifier" | "property_identifier"
        )
}

fn module_of(node: &Node) -> Option<Range<usize>> {
    let mut parents = std::iter::successors(node.parent(), Node::parent);
    let module = parents.find(|parent| parent.kind() == "mod_item")?;
    Some(module.byte_range())
}

fn is_variable(node: &Node) -> bool {
    node.parent().is_some_and(|parent| {
        let is_in = |field| parent.child_by_field_name(field) == Some(*node);
        let kind = parent.kind();
        is_in("pattern")
            || is_in("left")
            || (is_in("name") && (kind.contains("declarator") || kind.contains("parameter")))
            || matches!(
                kind,
                "closure_parameters" | "formal_parameters" | "lambda_parameters" | "parameters"
            )
    })
}

fn walk<'t>(root: Node<'t>, mut visit: impl FnMut(Node<'t>) -> bool) {
    let mut cursor = root.walk();
    loop {
        if visit(cursor.node()) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

impl<'a> Code<'a> {
    pub fn parse(path: &Path, text: &'a str) -> Option<Self> {
        let language = Language::supported(path).ok()?.refine(path, text);
        Self::of(language, text)
    }

    pub fn of(language: Language, text: &'a str) -> Option<Self> {
        let (grammar, _) = language.definition()?;
        let mut parser = Parser::new();
        parser.set_language(&grammar).ok()?;
        let tree = parser.parse(text, None)?;
        Some(Self {
            language,
            text,
            tree,
        })
    }

    fn of_node(&self, node: &Node) -> &'a str {
        &self.text[node.byte_range()]
    }

    pub fn with_comments_above(&self, line: usize) -> usize {
        let mut comments: Vec<(usize, usize, &str)> = Vec::new();
        walk(self.tree.root_node(), |node| {
            if !node.kind().contains("comment") {
                return true;
            }
            let start = node.start_byte();
            let before = self.text[..start].rsplit('\n').next().unwrap_or_default();
            if before.trim().is_empty() {
                let text = self.of_node(&node).trim_end();
                let row = node.start_position().row;
                comments.push((row, row + text.matches('\n').count(), text));
            }
            false
        });
        let mut first = line - 1;
        let is_about_code = |text: &str| !NOT_ABOUT_CODE.iter().any(|mark| text.starts_with(mark));
        while let Some((start, _, _)) = comments
            .iter()
            .find(|(_, end, text)| end + 1 == first && is_about_code(text))
        {
            first = *start;
        }
        if first == 0 && line > 1 {
            let end = self
                .text
                .split('\n')
                .take(line - 1)
                .map(|line| line.len() + 1);
            let above = self.text[..end.sum::<usize>()].to_lowercase();
            if ABOUT_THE_FILE.iter().any(|word| above.contains(word)) {
                return line;
            }
        }
        first + 1
    }

    pub fn starts(&self) -> Vec<Start> {
        let mut starts = vec![Start::Code; self.text.split('\n').count()];
        walk(self.tree.root_node(), |node| {
            let kind = node.kind();
            if !kind.contains("string") && kind != "heredoc_body" {
                return true;
            }
            let is_statement = node
                .parent()
                .is_some_and(|parent| parent.kind() == "expression_statement");
            let start = if self.language == Language::Python && is_statement {
                Start::Documentation
            } else {
                Start::String
            };
            let end = match node.end_position() {
                position if position.column == 0 => position.row,
                position => position.row + 1,
            };
            let is_whole = kind == "heredoc_body" && node.start_position().column == 0;
            let first = node.start_position().row + usize::from(!is_whole);
            for line in starts.iter_mut().take(end).skip(first) {
                *line = start;
            }
            false
        });
        starts
    }

    fn is_part(&self, node: &Node) -> bool {
        let before = self.text[..node.start_byte()].trim_end();
        (before.ends_with('.') && !before.ends_with(".."))
            || (before.ends_with("->") && matches!(self.language, Language::C | Language::Cpp))
            || before.ends_with("::")
            || before.ends_with("&.")
            || node.parent().is_some_and(|parent| {
                let is_label = matches!(parent.kind(), "keyword_argument" | "value_argument_label");
                is_label && parent.start_byte() == node.start_byte()
            })
    }

    pub fn names(&self, within: Range<usize>) -> Vec<(&'a str, usize)> {
        self.leaves(within, |node| is_name(node) && !self.is_part(node))
    }

    pub fn uses(&self, name: &str) -> Vec<usize> {
        let mut has_variable = false;
        let mut places = Vec::new();
        for (_, at) in self.leaves(0..self.text.len(), |node| {
            is_name(node) && !self.is_part(node) && self.of_node(node) == name
        }) {
            let node = self
                .tree
                .root_node()
                .descendant_for_byte_range(at, at + name.len());
            has_variable |= node.is_some_and(|node| is_variable(&node));
            places.push(at);
        }
        if has_variable {
            places.retain(|at| self.text[at + name.len()..].starts_with('('));
        }
        places
    }

    pub fn mentions(&self, name: &str) -> Vec<usize> {
        let found = self.leaves(0..self.text.len(), |node| {
            (is_name(node) || is_member(node)) && self.of_node(node) == name
        });
        found.into_iter().map(|(_, at)| at).collect()
    }

    fn leaves(
        &self,
        within: Range<usize>,
        is_meant: impl Fn(&Node) -> bool,
    ) -> Vec<(&'a str, usize)> {
        let mut found = Vec::new();
        walk(self.tree.root_node(), |node| {
            let is_outside = node.end_byte() <= within.start || node.start_byte() >= within.end;
            if is_outside || is_import(node.kind()) || self.is_required(&node) {
                return false;
            }
            if is_meant(&node) && within.contains(&node.start_byte()) {
                found.push((self.of_node(&node), node.start_byte()));
            }
            true
        });
        found
    }

    fn is_required(&self, node: &Node) -> bool {
        let is_script = matches!(
            self.language,
            Language::JavaScript | Language::TypeScript | Language::Tsx
        );
        let kinds = ["lexical_declaration", "variable_declaration"];
        is_script && kinds.contains(&node.kind()) && {
            let text = self.of_node(node);
            let value = text.split_once('=').map(|(_, value)| value.trim_start());
            value.is_some_and(|value| value.starts_with("require("))
        }
    }

    pub fn imports(&self) -> Vec<Import> {
        let mut imports = Vec::new();
        walk(self.tree.root_node(), |node| {
            let is_call = self.language == Language::Ruby
                && node.kind() == "call"
                && self.of_node(&node).starts_with("require");
            if !is_import(node.kind()) && !self.is_required(&node) && !is_call {
                return true;
            }
            let mut specs = Vec::new();
            if self.language == Language::Go {
                walk(node, |inner| {
                    if inner.kind() == "import_spec" {
                        specs.push(inner);
                    }
                    true
                });
            }
            if specs.is_empty() {
                specs.push(node);
            }
            imports.extend(specs.iter().map(|node| Import {
                range: node.start_byte()..node.start_byte() + self.of_node(node).trim_end().len(),
                names: self.bound(node),
                module: module_of(node),
            }));
            false
        });
        imports
    }

    fn bound(&self, import: &Node) -> Vec<String> {
        let text = self.of_node(import);
        let own = |name: &str| vec![name.to_owned()];
        match self.language {
            Language::C | Language::Cpp if text.starts_with('#') => return Vec::new(),
            Language::Ruby | Language::Swift => return Vec::new(),
            Language::CSharp if !text.contains('=') => return Vec::new(),
            Language::CSharp => {
                let name = text.split_once('=').map_or("", |(name, _)| name);
                return own(name.split_whitespace().last().unwrap_or_default());
            }
            Language::Go => {
                let mut words = text.split_whitespace();
                let first = words.next().unwrap_or_default();
                if !first.starts_with(['"', '`']) {
                    return if matches!(first, "_" | ".") {
                        Vec::new()
                    } else {
                        own(first)
                    };
                }
                let mut parts = first.trim_matches(['"', '`']).rsplit('/');
                let is_version = |part: &&str| {
                    part.strip_prefix('v')
                        .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
                };
                let name = parts.find(|part| !is_version(part)).unwrap_or_default();
                return own(name.split('.').next().unwrap_or_default());
            }
            _ => {}
        }
        let mut names: Vec<(String, usize)> = Vec::new();
        walk(*import, |node| {
            if is_name(&node) {
                let after = text[node.end_byte() - import.start_byte()..].trim_start();
                let word = after.split(|c: char| !c.is_alphanumeric()).next();
                let is_path = after.starts_with("::") || after.starts_with('.');
                let is_other = matches!(word, Some("as" | "import")) || after.starts_with(':');
                if !is_path && !is_other {
                    names.push((self.of_node(&node).to_owned(), node.start_byte()));
                }
            } else if node.kind() == "self" {
                let before = text[..node.start_byte() - import.start_byte()].rsplit_once("::{");
                let name = before.and_then(|(path, _)| path.rsplit([':', '{', ' ', ',']).next());
                names.extend(name.map(|name| (name.to_owned(), node.start_byte())));
            }
            true
        });
        if self.language == Language::Python && import.kind() == "import_statement" {
            let modules = text.trim_start_matches("import").split(',');
            let modules = modules.map(|module| match module.split_once(" as ") {
                Some((_, name)) => name.trim().to_owned(),
                None => module
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            });
            return modules.collect();
        }
        if matches!(self.language, Language::Java | Language::Kotlin) && text.contains(".*") {
            return Vec::new();
        }
        names.retain(|(name, _)| name != "require");
        names.into_iter().map(|(name, _)| name).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse<'a>(path: &str, text: &'a str) -> Code<'a> {
        Code::parse(Path::new(path), text).unwrap()
    }

    #[test]
    fn imports_say_what_they_make_known() {
        for (path, text, expected) in [
            (
                "a.rs",
                "use a::{b, c as d, e::{self, F}};\nuse std::io::*;\npub use x::Y;",
                "b d e F||Y",
            ),
            (
                "a.py",
                "import a.b, c as d\nfrom .x import (y,\n  z as w)\nfrom __future__ import annotations",
                "a d|y w|annotations",
            ),
            (
                "a.ts",
                "import D, { a as b, type C } from './x';\nimport * as ns from 'y';\nconst { q: r, s } = require('u');\nconst fs = require('fs');\nconst x = 1;",
                "D b C|ns|r s|fs",
            ),
            (
                "a.go",
                "package p\nimport (\n\t\"fmt\"\n\tx \"a/b\"\n\t\"c/d/v2\"\n)\nimport \"os\"",
                "fmt|x|d|os",
            ),
            (
                "A.java",
                "import a.b.C;\nimport static a.B.c;\nimport z.*;",
                "C|c|",
            ),
            ("a.kt", "import a.b.C\nimport a.D as E\n", "C|E"),
            ("a.cs", "using System.Text;\nusing X = A.B;\n", "|X"),
            (
                "a.cpp",
                "#include <vector>\nusing std::string;\n",
                "|string",
            ),
            ("a.swift", "import Foundation\n", ""),
            ("a.rb", "require 'json'\n", ""),
        ] {
            let imports = parse(path, text).imports();
            let names: Vec<String> = imports.iter().map(|one| one.names.join(" ")).collect();
            assert_eq!(names.join("|"), expected, "{path}");
        }
    }

    #[test]
    fn only_names_that_stand_alone_are_used() {
        for (path, text, expected) in [
            (
                "a.rs",
                "use a::B;\nfn f(x: C) { x.y(D::e(), \"z\"); /* w */ g!(h.i) }",
                "f x C x D g h",
            ),
            (
                "a.py",
                "def f(x):\n    return x.y(z, k=1, s=f'{w}')  # q",
                "f x x z w",
            ),
            ("a.ts", "const o = { a, b: c.d };\n", "o a c"),
            (
                "a.go",
                "package p\nfunc F() { fmt.Println(x) }",
                "p F fmt x",
            ),
        ] {
            let code = parse(path, text);
            let names = code.names(0..text.len());
            let names: Vec<&str> = names.iter().map(|(name, _)| *name).collect();
            assert_eq!(names.join(" "), expected, "{path}");
        }
    }

    #[test]
    fn comments_right_above_belong_to_the_code() {
        for (path, text, line, expected) in [
            ("a.rs", "use a;\n// b\n/* c\n\nd */\nfn e() {}", 6, 2),
            ("a.rs", "// b\n\n// c\nfn e() {}", 4, 3),
            ("a.rs", "let a; // b\nfn e() {}", 2, 2),
            ("a.rs", "//! b\nfn e() {}", 2, 2),
            ("a.js", "// Copyright A\nfunction e() {}", 2, 2),
            ("a.js", "// Adds.\nfunction e() {}", 2, 1),
            ("a.py", "#!/bin/python\n# b\ndef e(): pass", 3, 2),
            ("a.swift", "// MARK: - A\nfunc e() {}", 2, 2),
        ] {
            let found = parse(path, text).with_comments_above(line);
            assert_eq!(found, expected, "{text}");
        }
    }

    #[test]
    fn lines_in_strings_are_known() {
        for (path, text, expected) in [
            ("a.rs", "f(\"b\nc\", d);\ne", "01 0"),
            ("a.py", "'''b\nc'''\nx = '''\nd\n'''\ne", "0d 011 0"),
            ("a.js", "f(`b\n${c\n}d`)\ne", "011 0"),
            ("a.rb", "x = <<~A\n  b\n  c\nA\nd", "0111 0"),
            ("a.rb", "x = <<A\nb\nA\nd", "011 0"),
        ] {
            let starts = parse(path, text).starts();
            let found = starts.iter().map(|start| match start {
                Start::Code => '0',
                Start::String => '1',
                Start::Documentation => 'd',
            });
            let found: String = found.collect();
            assert_eq!(found, expected.replace(' ', ""), "{text}");
        }
    }
}
