use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};
use std::ops::Range;
use std::path::Path;

use serde::{Serialize, Serializer};
use tree_sitter::{Node, Parser, Tree};

use crate::blocks::{self, Block, blocks};
use crate::content::Content;
use crate::data::Parts;
use crate::encoding::{self, TextEncoding};
use crate::errors::Unparsed;
use crate::language::Language;
use crate::model::{Error, ErrorCode};
use crate::query::Query;
use crate::reader::{binary, cannot_read};
use crate::table::{Facts, Table};
use crate::{shell, swift};

pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
const MAX_LARGE_BYTES: u64 = 256 * 1024 * 1024;

const MAX_SCOPE: usize = 1000;

macro_rules! kinds {
    ($($kind:ident $name:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Kind { $($kind,)* }

        impl Kind {
            pub fn name(self) -> &'static str {
                match self { $(Self::$kind => $name,)* }
            }

            fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$kind),)* _ => None }
            }
        }
    };
}

kinds! {
    Actor "actor",
    Alter "alter",
    Annotation "annotation",
    Block "block",
    Class "class",
    Column "column",
    Columns "columns",
    Concept "concept",
    Config "config",
    Const "const",
    Constructor "constructor",
    Cte "cte",
    Data "data",
    Delegate "delegate",
    Destructor "destructor",
    Directive "directive",
    Element "element",
    Elements "elements",
    Enum "enum",
    Event "event",
    Extension "extension",
    Field "field",
    Fragment "fragment",
    Function "function",
    Impl "impl",
    Index "index",
    Indexer "indexer",
    Input "input",
    Interface "interface",
    Item "item",
    Items "items",
    Key "key",
    Keys "keys",
    Macro "macro",
    Message "message",
    Method "method",
    Module "module",
    Mutation "mutation",
    Namespace "namespace",
    Object "object",
    Operator "operator",
    Output "output",
    Package "package",
    Policy "policy",
    Procedure "procedure",
    Property "property",
    Protocol "protocol",
    Provider "provider",
    Query "query",
    Record "record",
    Resource "resource",
    Row "row",
    Rows "rows",
    Rpc "rpc",
    Scalar "scalar",
    Schema "schema",
    Section "section",
    Sequence "sequence",
    Service "service",
    Stage "stage",
    Statement "statement",
    Statements "statements",
    Static "static",
    Step "step",
    Struct "struct",
    Subscription "subscription",
    Table "table",
    Target "target",
    Trait "trait",
    Trigger "trigger",
    Type "type",
    Union "union",
    Variable "variable",
    View "view",
}

impl Serialize for Kind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl Kind {
    fn has_methods(self) -> bool {
        matches!(
            self,
            Self::Actor
                | Self::Class
                | Self::Enum
                | Self::Extension
                | Self::Impl
                | Self::Interface
                | Self::Object
                | Self::Protocol
                | Self::Record
                | Self::Struct
                | Self::Trait
                | Self::Union
        )
    }

    pub(crate) fn is_data(self) -> bool {
        matches!(
            self,
            Self::Element | Self::Elements | Self::Item | Self::Items | Self::Key | Self::Keys
        )
    }

    pub(crate) fn is_code(self) -> bool {
        matches!(
            self,
            Self::Constructor
                | Self::Destructor
                | Self::Event
                | Self::Function
                | Self::Indexer
                | Self::Method
                | Self::Operator
                | Self::Procedure
                | Self::Property
        )
    }

    pub(crate) fn is_run(self) -> bool {
        matches!(self, Self::Section | Self::Rows | Self::Statements)
    }

    pub(crate) fn is_value(self) -> bool {
        matches!(self, Self::Const | Self::Static | Self::Variable)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub kind: Kind,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub depth: usize,
    pub signature: String,
    pub signature_range: Range<usize>,
    pub is_declaration: bool,
}

impl Symbol {
    pub fn holds(&self, line: usize) -> bool {
        (self.start..=self.end).contains(&line)
    }
}

#[derive(Debug)]
pub struct Outline {
    pub text: String,
    pub language: Language,
    pub encoding: TextEncoding,
    pub replacements: usize,
    pub total_lines: usize,
    pub unparsed: Unparsed,
    pub symbols: Vec<Symbol>,
    pub(crate) tree: Structure,
}

#[derive(Debug)]
pub(crate) enum Structure {
    Code(Tree),
    Data(Parts),
    Table(Box<Facts>, Unparsed),
    Plain(Unparsed),
}

impl Structure {
    fn unparsed(&self, text: &str) -> Unparsed {
        match self {
            Self::Code(tree) => Unparsed::of(tree.root_node(), text),
            Self::Data(parts) => parts.unparsed(),
            Self::Plain(unparsed) | Self::Table(_, unparsed) => unparsed.clone(),
        }
    }
}

pub fn parse(path: &Path) -> Result<Outline, Error> {
    parse_content(path, &mut Content::open(path)?)
}

pub(crate) fn max_bytes(path: &Path) -> u64 {
    match Language::of(path) {
        Some(language) if language.may_be_large() => MAX_LARGE_BYTES,
        _ => MAX_BYTES,
    }
}

pub(crate) struct Text {
    pub text: String,
    pub language: Language,
    pub encoding: TextEncoding,
    pub replacements: usize,
}

pub(crate) fn read_text(path: &Path, file: &mut Content) -> Result<Text, Error> {
    let failed = |error| cannot_read(path, &error);
    let Some(encoding) = encoding::sniff(file).map_err(failed)? else {
        return Err(binary(path));
    };
    let language = match Language::supported(path) {
        Ok(language) => language,
        Err(error) => script_language(file).map_err(failed)?.ok_or(error)?,
    };
    if file.size().map_err(failed)? > max_bytes(path) {
        return Err(too_large(path));
    }
    let (text, encoding, replacements) = decode(file, encoding).map_err(failed)?;
    Ok(Text {
        language: language.refine(path, &text),
        text,
        encoding,
        replacements,
    })
}

pub(crate) fn parse_content(path: &Path, file: &mut Content) -> Result<Outline, Error> {
    let Text {
        text,
        language,
        encoding,
        replacements,
    } = read_text(path, file)?;
    let (tree, symbols) = symbols_of(&text, language);
    let breaks = text.bytes().filter(|byte| *byte == b'\n').count();
    let open_line = !text.is_empty() && !text.ends_with('\n');
    let total_lines = breaks + usize::from(open_line);
    let unparsed = tree.unparsed(&text);
    Ok(Outline {
        text,
        language,
        encoding,
        replacements,
        total_lines,
        unparsed,
        symbols,
        tree,
    })
}

fn script_language(file: &mut Content) -> std::io::Result<Option<Language>> {
    let mut start = Vec::new();
    file.rewind()?;
    file.by_ref().take(200).read_to_end(&mut start)?;
    file.rewind()?;
    let line = String::from_utf8_lossy(&start);
    let line = line.lines().next().unwrap_or_default();
    Ok(Language::of_script(line).filter(|language| language.is_included()))
}

#[derive(Debug)]
pub struct Parsed {
    pub language: Language,
    pub symbols: Vec<Symbol>,
    tree: Structure,
}

impl Parsed {
    pub fn has_errors(&self) -> bool {
        match &self.tree {
            Structure::Code(tree) => tree.root_node().has_error(),
            Structure::Data(parts) => !parts.unparsed().is_empty(),
            Structure::Plain(unparsed) | Structure::Table(_, unparsed) => !unparsed.is_empty(),
        }
    }

    pub fn unparsed(&self, text: &str) -> Unparsed {
        self.tree.unparsed(text)
    }
}

pub fn parse_text(path: &Path, text: &str) -> Result<Parsed, Error> {
    let language = Language::with_symbols(path)?;
    if text.len() as u64 > MAX_BYTES {
        return Err(too_large(path));
    }
    let language = language.refine(path, text);
    let (tree, symbols) = symbols_of(text, language);
    Ok(Parsed {
        language,
        symbols,
        tree,
    })
}

fn too_large(path: &Path) -> Error {
    Error::new(
        ErrorCode::Io,
        format!(
            "'{}' is over {} MB, the limit for outlines",
            path.display(),
            max_bytes(path) / (1024 * 1024)
        ),
    )
}

pub(crate) fn decode(
    file: &mut Content,
    mut encoding: TextEncoding,
) -> std::io::Result<(String, TextEncoding, usize)> {
    let mut text = String::new();
    let mut replacements = encoding::decode(file, encoding, |piece| text += piece)?;
    if replacements.is_none() {
        encoding = encoding::identify(file)?;
        text.clear();
        replacements = encoding::decode(file, encoding, |piece| text += piece)?;
    }
    Ok((text, encoding, replacements.unwrap_or_default()))
}

fn symbols_of(text: &str, language: Language) -> (Structure, Vec<Symbol>) {
    if language.is_table() {
        let table = Table::new(text, language);
        let tree = Structure::Table(Box::new(table.facts), table.unparsed);
        return (tree, table.symbols);
    }
    if language.is_data() {
        let parts = Parts::new(text, language);
        let symbols = parts.symbols(text);
        return (Structure::Data(parts), symbols);
    }
    if language.is_secondary() {
        let (symbols, unparsed) = match language {
            Language::Sql => crate::sql::symbols(text),
            Language::Docker => crate::docker::symbols(text),
            Language::Make => crate::make::symbols(text),
            _ => crate::braces::symbols(text, language),
        };
        return (Structure::Plain(unparsed), symbols);
    }
    #[cfg(feature = "markdown")]
    if language.is_markdown() {
        let sections = crate::markdown::sections(text, language);
        return (Structure::Plain(Unparsed::default()), sections);
    }
    let (grammar, query) = language.definition().expect("the language is supported");
    let query = Query::new(&grammar, query);
    let mut parser = Parser::new();
    parser
        .set_language(&grammar)
        .expect("the grammar fits the library");
    let mut tree = parser.parse(text, None).expect("nothing cancels parsing");
    if language == Language::Swift && tree.root_node().has_error() {
        tree = swift::reparse(&mut parser, text, tree);
    }
    let symbols = Finder::run(text, language, &query, &tree);
    (Structure::Code(tree), symbols)
}

struct Found {
    kind: Kind,
    pattern: usize,
    key: usize,
    name: String,
    scope: String,
    node: usize,
    range: Range<usize>,
    body: Option<usize>,
    is_member: bool,
    is_field: bool,
    is_file_scoped: bool,
}

struct Accessor {
    range: Range<usize>,
    has_body: bool,
}

struct Extra {
    range: Range<usize>,
    attaches: bool,
}

struct Finder<'a> {
    text: &'a str,
    language: Language,
    lines: Vec<usize>,
    above: Vec<Extra>,
    hidden: Vec<Range<usize>>,
    tails: Vec<Range<usize>>,
    code: Vec<Range<usize>>,
    accessors: Vec<Accessor>,
}

#[derive(Default)]
struct Captures<'q, 't>(Vec<(&'q str, Node<'t>)>);

impl<'t> Captures<'_, 't> {
    fn get(&self, name: &str) -> Option<Node<'t>> {
        let found = self.0.iter().find(|(other, _)| *other == name);
        found.map(|(_, node)| *node)
    }
}

impl<'a> Finder<'a> {
    fn run(text: &'a str, language: Language, query: &Query, tree: &Tree) -> Vec<Symbol> {
        let breaks = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
        let mut finder = Self {
            text,
            language,
            lines: std::iter::once(0)
                .chain(breaks.map(|(index, _)| index + 1))
                .collect(),
            above: Vec::new(),
            hidden: Vec::new(),
            tails: Vec::new(),
            code: Vec::new(),
            accessors: Vec::new(),
        };
        let mut found = finder.search(query, tree);
        if language == Language::Shell && tree.root_node().has_error() {
            let functions = shell::functions(text).into_iter();
            found.extend(functions.map(|function| Found {
                kind: Kind::Function,
                pattern: usize::MAX,
                key: function.name.start,
                name: text[function.name].to_owned(),
                scope: String::new(),
                node: usize::MAX,
                range: function.range,
                body: Some(function.body),
                is_member: false,
                is_field: false,
                is_file_scoped: false,
            }));
        }
        finder.above.sort_by_key(|extra| extra.range.end);
        finder.hidden.sort_by_key(|range| range.start);
        found.sort_by_key(|symbol| (symbol.key, symbol.pattern));
        found.dedup_by_key(|symbol| symbol.key);
        finder.complete_properties(&mut found);
        if language == Language::Shell {
            let mut known = HashSet::new();
            found.retain(|symbol| !symbol.kind.is_value() || known.insert(symbol.name.clone()));
        }
        found.sort_by_key(|symbol| (symbol.range.start, usize::MAX - symbol.range.end));
        let symbols = finder.nest(found);
        finder.with_blocks(tree, symbols)
    }

    fn search(&mut self, query: &Query, tree: &Tree) -> Vec<Found> {
        let mut found = Vec::new();
        let mut outer: HashMap<usize, (usize, Range<usize>)> = HashMap::new();
        query.run(tree, |one| {
            let mut captures = Captures::default();
            for (name, node) in one.captures {
                match name {
                    "comment" => self.add_comment(node.byte_range()),
                    "attribute" => {
                        self.hidden.push(node.byte_range());
                        self.above.push(Extra {
                            range: node.byte_range(),
                            attaches: true,
                        });
                    }
                    "annotation" => self.hidden.push(node.byte_range()),
                    "tail" => self.tails.push(node.byte_range()),
                    "code" => self.code.push(node.byte_range()),
                    name => captures.0.push((name, node)),
                }
            }
            if let (Some(around), Some(inner)) = (captures.get("outer"), captures.get("inner")) {
                outer.insert(inner.id(), (around.id(), around.byte_range()));
            }
            if let Some(accessor) = captures.get("accessor") {
                self.accessors.push(Accessor {
                    range: accessor.byte_range(),
                    has_body: captures.get("body").is_some(),
                });
            }
            found.extend(self.resolve(one.pattern, &captures));
        });
        for symbol in &mut found {
            let mut node = symbol.node;
            while let Some((id, range)) = outer.get(&node) {
                if self.language == Language::Go
                    && self.text[range.start..symbol.range.start].contains('(')
                {
                    break;
                }
                node = *id;
                symbol.range = range.clone();
            }
        }
        found
    }

    fn complete_properties(&self, found: &mut Vec<Found>) {
        let is_property = |symbol: &Found| symbol.kind == Kind::Property || symbol.kind.is_value();
        if !self.accessors.is_empty() {
            let mut ends: BTreeMap<usize, usize> = found
                .iter()
                .enumerate()
                .filter(|(_, symbol)| is_property(symbol))
                .map(|(index, symbol)| (symbol.range.end, index))
                .collect();
            for accessor in &self.accessors {
                let Some((&end, &index)) = ends.range(..=accessor.range.start).next_back() else {
                    continue;
                };
                ends.remove(&end);
                ends.insert(accessor.range.end, index);
                let symbol = &mut found[index];
                symbol.range.end = accessor.range.end;
                symbol.body.get_or_insert(accessor.range.start);
                if accessor.has_body {
                    symbol.kind = Kind::Property;
                    symbol.is_field = false;
                }
            }
        }
        found.retain_mut(|symbol| {
            if !symbol.is_field {
                return true;
            }
            let end = symbol.body.unwrap_or(symbol.range.end);
            let line = self.text[symbol.key..end].trim_end().find('\n');
            let line = line.map(|length| symbol.key + length);
            let first = self
                .code
                .partition_point(|code| code.start < symbol.range.start);
            let code = self.code.get(first).map(|code| code.start);
            let code = code.filter(|start| *start < symbol.range.end);
            let body = line.into_iter().chain(code).min();
            symbol.body = symbol.body.into_iter().chain(body).min();
            body.is_some()
        });
    }

    fn add_comment(&mut self, range: Range<usize>) {
        self.hidden.push(range.clone());
        if !self.before_on_line(range.start).trim_start().is_empty() {
            return;
        }
        let text = &self.text[range.clone()];
        let is_doc = (text.starts_with("///") && !text.starts_with("////"))
            || (text.starts_with("/**") && !text.starts_with("/***") && text != "/**/");
        let is_setting = text.starts_with('#')
            && self.line_of(range.start) <= 3
            && ["#!", "coding:", "coding=", "frozen_string_literal:"]
                .iter()
                .any(|setting| text.contains(setting));
        let attaches = is_doc || (self.language.plain_comments_document() && !is_setting);
        self.above.push(Extra { range, attaches });
    }

    fn resolve(&self, pattern: usize, captures: &Captures) -> Option<Found> {
        let mut symbols = captures.0.iter();
        let (mut kind, node) =
            symbols.find_map(|(name, node)| Some((name.strip_prefix("symbol.")?, *node)))?;
        let is_member = kind == "member";
        let is_fixed_field = kind == "fixed_field";
        let is_field = kind == "field";
        if is_member {
            kind = "method";
        } else if is_fixed_field {
            kind = "const";
        } else if is_field {
            kind = "property";
        }
        let mut kind = Kind::from_name(kind).expect("the query names a known kind");
        let name_node = captures.get("name");
        if is_fixed_field && !self.is_constant_field(node.start_byte(), name_node?.start_byte()) {
            return None;
        }
        if captures
            .get("value")
            .is_some_and(|value| self.of(value).starts_with("require("))
        {
            return None;
        }
        let mut key = name_node.map_or(node.start_byte(), |name| name.start_byte());
        let mut scope = String::new();
        let is_c = matches!(self.language, Language::C | Language::Cpp);
        let name = if let Some(declarator) = captures.get("declarator") {
            let declared = self.declared(declarator)?;
            key = declared.key;
            scope = declared.scope;
            let is_code = declared.is_function;
            match kind {
                Kind::Variable if is_code => kind = Kind::Function,
                Kind::Method if !is_code => {
                    if !self.is_constant_field(node.start_byte(), key) {
                        return None;
                    }
                    kind = Kind::Const;
                }
                Kind::Function if !is_code => return None,
                _ => {}
            }
            declared.name
        } else if let Some(target) = captures.get("target") {
            let path = self.assigned_path(target)?;
            let (last, before) = path.split_last()?;
            if kind == Kind::Function && !before.is_empty() {
                kind = Kind::Method;
            }
            if kind == Kind::Variable && *last != "exports" {
                return None;
            }
            scope = before.join("::");
            (*last).to_owned()
        } else if kind == Kind::Impl {
            let on = self.type_name(captures.get("type")?);
            key = node.start_byte();
            match captures.get("trait") {
                Some(name) => format!("{} for {on}", collapse(self.of(name))),
                None => on,
            }
        } else if let Some(name) = name_node {
            if kind == Kind::Extension && name.kind() == "user_type" {
                self.type_path(name)?
            } else if is_c {
                let declared = self.declared(name)?;
                scope = declared.scope;
                declared.name
            } else {
                self.plain_name(kind, self.of(name))
            }
        } else {
            match kind {
                Kind::Indexer if self.language == Language::Swift => "subscript".to_owned(),
                Kind::Indexer => "this".to_owned(),
                Kind::Constructor if self.language == Language::Swift => "init".to_owned(),
                Kind::Constructor => "constructor".to_owned(),
                Kind::Destructor => "deinit".to_owned(),
                Kind::Object => "Companion".to_owned(),
                Kind::Operator => self.operator_name(node)?,
                _ => "default".to_owned(),
            }
        };
        if let Some(receiver) = captures.get("receiver")
            && self.language == Language::Kotlin
        {
            scope = self.type_path(receiver).unwrap_or_default();
        } else if let Some(receiver) = captures.get("receiver") {
            let text = self.of(receiver).trim_matches(['(', ')', ' ']);
            let text = text.split('[').next().unwrap_or_default();
            let last = text.split_whitespace().last().unwrap_or_default();
            scope = last.trim_start_matches('*').to_owned();
        }
        let is_blank = name == "_" && (kind.is_value() || self.language == Language::Go);
        if name.is_empty() || is_blank {
            return None;
        }
        let body = captures.get("body").or_else(|| {
            let body = node.child_by_field_name("body");
            body.filter(|body| !self.of(*body).starts_with('('))
        });
        let mut body = body.map(|body| body.start_byte());
        if is_c && body.is_some() {
            let mut cursor = node.walk();
            let mut children = node.children(&mut cursor);
            let list = children.find(|child| child.kind() == "field_initializer_list");
            body = list.map(|list| list.start_byte()).or(body);
        }
        Some(Found {
            kind,
            pattern,
            key,
            name,
            scope,
            node: node.id(),
            range: node.byte_range(),
            body,
            is_member,
            is_field,
            is_file_scoped: node.kind() == "file_scoped_namespace_declaration",
        })
    }

    fn of(&self, node: Node) -> &'a str {
        &self.text[node.byte_range()]
    }

    fn is_constant_field(&self, start: usize, name: usize) -> bool {
        let words = self.text[start..name].split(|c: char| !c.is_alphanumeric());
        let words: Vec<&str> = words.collect();
        let has = |word| words.contains(&word);
        has("constexpr")
            || (has("const") && self.language == Language::CSharp)
            || (has("static") && (has("const") || has("readonly") || has("final")))
    }

    fn plain_name(&self, kind: Kind, name: &str) -> String {
        match kind {
            Kind::Namespace => collapse(name)
                .trim_matches(['"', '\''])
                .replace(". ", ".")
                .replace('.', "::"),
            Kind::Destructor => format!("~{name}"),
            Kind::Type if self.language == Language::Python => {
                name.split('[').next().unwrap_or_default().trim().to_owned()
            }
            _ if name.starts_with(['"', '\'', '`']) => {
                name.trim_matches(['"', '\'', '`']).to_owned()
            }
            _ => collapse(name),
        }
    }

    fn type_name(&self, mut node: Node) -> String {
        while let ("generic_type" | "reference_type", Some(inner)) =
            (node.kind(), node.child_by_field_name("type"))
        {
            node = inner;
        }
        collapse(self.of(node))
    }

    fn type_path(&self, mut node: Node) -> Option<String> {
        loop {
            let mut cursor = node.walk();
            let mut children = node.named_children(&mut cursor);
            if node.kind() == "user_type" {
                let parts = children.filter(|child| child.kind() == "type_identifier");
                let parts: Vec<&str> = parts.map(|part| self.of(part).trim_matches('`')).collect();
                return Some(parts.join("::"));
            }
            node = children.find(|child| {
                ["user_type", "nullable_type", "parenthesized_type"].contains(&child.kind())
            })?;
        }
    }

    fn operator_name(&self, node: Node) -> Option<String> {
        let mut cursor = node.walk();
        let mut children = node.children(&mut cursor);
        let keyword = children.find(|child| child.kind() == "operator")?;
        let end = node.child_by_field_name("parameters")?.start_byte();
        Some(joined_operator(&self.text[keyword.end_byte()..end]))
    }

    fn assigned_path(&self, target: Node) -> Option<Vec<&'a str>> {
        let text = self.of(target);
        let is_name = |c: char| c.is_alphanumeric() || "_$#.".contains(c);
        if !text.chars().all(is_name) || text.starts_with("this.") {
            return None;
        }
        let path = text.strip_prefix("module.").unwrap_or(text);
        if path == "exports" {
            return Some(vec![path]);
        }
        let path = path.strip_prefix("exports.").unwrap_or(path);
        Some(
            path.split('.')
                .filter(|part| *part != "prototype")
                .collect(),
        )
    }

    fn declared(&self, mut node: Node) -> Option<Declared> {
        let mut is_function = false;
        let mut scopes = Vec::new();
        loop {
            let next = node.child_by_field_name("declarator");
            match node.kind() {
                "qualified_identifier" => {
                    if let Some(mut scope) = node.child_by_field_name("scope") {
                        if scope.kind() == "template_type" {
                            scope = scope.child_by_field_name("name")?;
                        }
                        scopes.push(collapse(self.of(scope)));
                    }
                    node = node.child_by_field_name("name")?;
                }
                "template_type" | "template_function" | "template_method" => {
                    node = node.child_by_field_name("name")?;
                }
                "operator_cast" => {
                    let end = next.map_or(node.end_byte(), |next| next.start_byte());
                    let text = &self.text[node.start_byte()..end];
                    let to = text.split_once("operator").map_or(text, |(_, to)| to);
                    return Some(Declared {
                        key: node.start_byte(),
                        name: joined_operator(to),
                        scope: scopes.join("::"),
                        is_function: true,
                    });
                }
                kind if kind.ends_with("declarator") => {
                    is_function = kind == "function_declarator"
                        || (is_function && kind == "parenthesized_declarator");
                    node = match next {
                        Some(next) => next,
                        None => {
                            let mut cursor = node.walk();
                            let mut children = node.named_children(&mut cursor);
                            children.find(|child| {
                                child.kind().ends_with("declarator")
                                    || child.kind().ends_with("identifier")
                            })?
                        }
                    };
                }
                kind => {
                    let text = self.of(node);
                    let name = match kind {
                        "operator_name" => joined_operator(text.strip_prefix("operator")?),
                        "destructor_name" => text.split_whitespace().collect(),
                        _ => collapse(text),
                    };
                    return Some(Declared {
                        key: node.start_byte(),
                        name,
                        scope: scopes.join("::"),
                        is_function,
                    });
                }
            }
        }
    }

    fn nest(&self, found: Vec<Found>) -> Vec<(Range<usize>, Symbol)> {
        struct Around {
            range: Range<usize>,
            kind: Kind,
            scope: String,
            name: String,
            depth: usize,
        }
        let is_c = matches!(self.language, Language::C | Language::Cpp);
        let namespaces: HashSet<&str> = found
            .iter()
            .filter(|symbol| symbol.kind == Kind::Namespace)
            .filter_map(|symbol| symbol.name.rsplit("::").next())
            .collect();
        let mut symbols = Vec::new();
        let mut stack: Vec<Around> = Vec::new();
        for symbol in &found {
            let range = &symbol.range;
            while let Some(around) = stack.last()
                && (around.range.end <= range.start || around.range == *range)
            {
                stack.pop();
            }
            let around = stack.last();
            let around_kind = around.map(|around| around.kind);
            if (symbol.is_member && around_kind != Some(Kind::Variable))
                || (symbol.kind.is_value() && around_kind.is_some_and(Kind::is_code))
                || (is_c && symbol.kind.is_value() && around_kind == Some(Kind::Variable))
            {
                continue;
            }
            if around.is_some_and(|around| {
                around.kind == Kind::Type && is_c && around.name == symbol.name
            }) {
                continue;
            }

            let is_beside = around_kind == Some(Kind::Type)
                || (is_c && around_kind.is_some_and(Kind::is_value));
            let outer_scope = match around {
                Some(around) if is_beside => around.scope.rsplit_once("::").map_or("", |(s, _)| s),
                Some(around) => &around.scope,
                None => "",
            };
            let scope = joined(outer_scope, &symbol.scope);
            let owner = match symbol.scope.rsplit("::").next() {
                Some(name) if !name.is_empty() => {
                    (is_c && !namespaces.contains(name)).then_some(name)
                }
                _ => around
                    .filter(|around| around.kind.has_methods())
                    .map(|around| around.name.as_str()),
            };
            let mut kind = symbol.kind;
            if kind == Kind::Function {
                if self.language == Language::Ruby && around.is_some() {
                    kind = Kind::Method;
                } else if let Some(owner) = owner {
                    let owner = owner.rsplit("::").next();
                    kind = if self.language != Language::Cpp {
                        Kind::Method
                    } else if symbol.name.starts_with('~') {
                        Kind::Destructor
                    } else if owner == Some(&symbol.name) {
                        Kind::Constructor
                    } else {
                        Kind::Method
                    };
                }
            }
            let name = joined(&scope, &symbol.name);
            let depth = around.map_or(0, |around| around.depth);
            let lines = self.lines_of(symbol);
            let symbol_here = Symbol {
                kind,
                start: lines.start,
                end: lines.end,
                depth,
                signature: self.signature(symbol),
                signature_range: self.signature_range(symbol),
                is_declaration: self.is_declaration(symbol, kind),
                name: name.clone(),
            };
            symbols.push((range.clone(), symbol_here));
            let scope = match symbol.kind {
                Kind::Impl => {
                    let on = symbol.name.rsplit(" for ").next().unwrap_or_default();
                    joined(&scope, on)
                }
                _ if name.len() > MAX_SCOPE => scope,
                _ => name,
            };
            stack.push(Around {
                range: range.clone(),
                kind,
                scope,
                name: symbol.name.clone(),
                depth: depth + usize::from(!symbol.is_file_scoped),
            });
        }
        symbols
    }

    fn with_blocks(&self, tree: &Tree, listed: Vec<(Range<usize>, Symbol)>) -> Vec<Symbol> {
        struct Around {
            range: Range<usize>,
            depth: usize,
            blocks: Vec<Block>,
        }
        let is_long = |symbol: &Symbol| {
            (symbol.kind.is_code() || symbol.kind.is_value())
                && symbol.end + 1 - symbol.start >= blocks::LONG
        };
        let has_long = listed.iter().any(|(_, symbol)| is_long(symbol));
        let mut symbols = Vec::with_capacity(listed.len());
        let mut stack: Vec<Around> = Vec::new();
        let ranges: Vec<Range<usize>> = if has_long {
            listed.iter().map(|(range, _)| range.clone()).collect()
        } else {
            Vec::new()
        };
        for (index, (range, mut symbol)) in listed.into_iter().enumerate() {
            if !has_long {
                symbols.push(symbol);
                continue;
            }
            while stack
                .pop_if(|around| around.range.end <= range.start)
                .is_some()
            {}
            let depth = stack.last().map_or(0, |around| {
                let holds = |block: &&Block| {
                    block.range.start <= range.start && range.end <= block.range.end
                };
                around.depth + around.blocks.iter().filter(holds).count()
            });
            symbol.depth += depth;
            let mut found = Vec::new();
            if is_long(&symbol) {
                let nested = ranges[index + 1..].iter();
                let nested = nested.take_while(|other| other.start < range.end);
                let nested = nested.filter(|other| **other != range).cloned().collect();
                found = blocks(
                    tree.root_node(),
                    self.text,
                    range.clone(),
                    &nested,
                    symbol.kind.is_value(),
                );
            }
            let scope = symbol.name.clone();
            let inner_depth = symbol.depth + 1;
            symbols.push(symbol);
            found.sort_by_key(|block| (block.range.start, usize::MAX - block.range.end));
            symbols.extend(found.iter().map(|block| Symbol {
                kind: Kind::Block,
                name: joined(&scope, &block.name),
                start: block.lines.start,
                end: block.lines.end,
                depth: inner_depth + block.depth,
                signature: block.label.clone(),
                signature_range: block.range.clone(),
                is_declaration: false,
            }));
            stack.push(Around {
                range,
                depth,
                blocks: found,
            });
        }
        symbols.sort_by_key(|symbol| symbol.start);
        symbols
    }

    fn signature_range(&self, symbol: &Found) -> Range<usize> {
        let mut start = symbol.range.start;
        let end = symbol.body.unwrap_or(symbol.range.end);
        let first = self.hidden.partition_point(|range| range.start < start);
        for hidden in &self.hidden[first..] {
            start += self.leading_space(start);
            if hidden.start != start || hidden.end >= end {
                break;
            }
            start = hidden.end;
        }
        start += self.leading_space(start);
        let mut text = self.text.get(start..end).unwrap_or_default();
        if symbol.has_long_value() {
            text = text.lines().next().unwrap_or_default();
        }
        start..start + text.trim_end_matches(is_opening).len()
    }

    fn leading_space(&self, position: usize) -> usize {
        let rest = &self.text[position..];
        rest.len() - rest.trim_start().len()
    }

    fn is_declaration(&self, symbol: &Found, kind: Kind) -> bool {
        let is_c = match self.language {
            Language::C | Language::Cpp => true,
            Language::TypeScript | Language::Tsx => false,
            _ => return false,
        };
        let text = &self.text[symbol.range.clone()];
        match kind {
            _ if symbol.body.is_some() => false,
            Kind::Variable => is_c && text.starts_with("extern") && !text.contains('='),
            Kind::Type if is_c => {
                let text = text.trim_end_matches([';', ' ']);
                let mut words = text.split_whitespace().rev();
                words.next() == words.next()
            }
            kind => kind.is_code(),
        }
    }

    fn lines_of(&self, symbol: &Found) -> Range<usize> {
        let start = self.start_of(symbol);
        let mut end = if symbol.is_file_scoped {
            let line = self.line_of(symbol.key);
            self.lines
                .get(line)
                .map_or(self.text.len(), |next| next - 1)
        } else {
            self.end_of(&symbol.range)
        };
        let next_line = self.lines.get(self.line_of(end)).copied();
        let next_line = next_line.unwrap_or(self.text.len());
        let first = self.tails.partition_point(|tail| tail.start < end);
        let tails = self.tails[first..].iter();
        for tail in tails.take_while(|tail| tail.start < next_line) {
            end = tail.end;
        }
        self.line_of(start)..self.line_of(end.max(start + 1) - 1)
    }

    fn end_of(&self, range: &Range<usize>) -> usize {
        let mut end = range.end;
        loop {
            end = range.start + self.text[range.start..end].trim_end().len();
            let after = self.above.partition_point(|extra| extra.range.end < end);
            match self.above.get(after) {
                Some(comment)
                    if self.language == Language::Python
                        && comment.range.end == end
                        && comment.range.start > range.start =>
                {
                    end = comment.range.start;
                }
                _ => return end,
            }
        }
    }

    fn start_of(&self, symbol: &Found) -> usize {
        let mut start = symbol.range.start;
        let mut position = start;
        let is_c = matches!(self.language, Language::C | Language::Cpp);
        if is_c && !symbol.kind.is_value() {
            let before = self.before_on_line(position);
            position -= before.trim_start().len();
        }
        let mut index = self
            .above
            .partition_point(|extra| extra.range.end <= position);
        while index > 0 {
            index -= 1;
            let extra = &self.above[index];
            if extra.range.end > position {
                continue;
            }
            let end = extra.range.start + self.text[extra.range.clone()].trim_end().len();
            let gap = &self.text[end..position];
            if !gap.trim().is_empty() || gap.matches('\n').count() > 1 {
                break;
            }
            position = extra.range.start;
            if extra.attaches {
                start = position;
            }
        }
        start
    }

    fn signature(&self, symbol: &Found) -> String {
        let end = symbol.body.unwrap_or(symbol.range.end);
        let mut position = symbol.range.start;
        let mut text = String::new();
        let first = self.hidden.partition_point(|range| range.start < position);
        for hidden in &self.hidden[first..] {
            if hidden.start >= end {
                break;
            }
            if hidden.start >= position {
                text += &self.text[position..hidden.start];
                text.push(' ');
                position = hidden.end;
            }
        }
        text += self.text.get(position..end).unwrap_or_default();
        let mut text = text.trim();
        if symbol.has_long_value() {
            text = text.lines().next().unwrap_or_default();
        }
        let text = text.trim_end_matches(is_opening);
        let text = match self.language {
            Language::Kotlin | Language::Swift if symbol.body.is_some() => {
                text.strip_suffix(" =").unwrap_or(text)
            }
            _ => text,
        };
        let ends_with_colon = self.language == Language::Python && symbol.body.is_some();
        collapse(if ends_with_colon {
            text.trim_end_matches(':')
        } else {
            text
        })
    }

    fn line_of(&self, position: usize) -> usize {
        self.lines.partition_point(|start| *start <= position)
    }

    fn before_on_line(&self, position: usize) -> &'a str {
        &self.text[self.lines[self.line_of(position) - 1]..position]
    }
}

impl Found {
    fn has_long_value(&self) -> bool {
        let is_long = matches!(self.kind, Kind::Macro | Kind::Type) || self.kind.is_value();
        is_long && self.body.is_none()
    }
}

fn is_opening(c: char) -> bool {
    matches!(c, '{' | ' ' | '\\' | '\r' | '\n' | '\t')
}

struct Declared {
    key: usize,
    name: String,
    scope: String,
    is_function: bool,
}

fn joined(scope: &str, name: &str) -> String {
    if scope.is_empty() {
        name.to_owned()
    } else if name.is_empty() {
        scope.to_owned()
    } else {
        format!("{scope}::{name}")
    }
}

fn joined_operator(to: &str) -> String {
    let to = collapse(to);
    let space = if to.starts_with(char::is_alphabetic) {
        " "
    } else {
        ""
    };
    format!("operator{space}{to}")
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
