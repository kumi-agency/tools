use std::ops::Range;

use super::lexer::{Lexer, Token};
use crate::syntax::Kind;

const MAX_HEAD: usize = 24;
const MAX_TABLES: usize = 20;
const MAX_COLUMNS: usize = 2000;

const OBJECTS: [(&str, Kind); 21] = [
    ("TABLE", Kind::Table),
    ("VIEW", Kind::View),
    ("FUNCTION", Kind::Function),
    ("FUNC", Kind::Function),
    ("AGGREGATE", Kind::Function),
    ("MACRO", Kind::Macro),
    ("PROCEDURE", Kind::Procedure),
    ("PROC", Kind::Procedure),
    ("PACKAGE", Kind::Package),
    ("TRIGGER", Kind::Trigger),
    ("EVENT", Kind::Event),
    ("INDEX", Kind::Index),
    ("TYPE", Kind::Type),
    ("DOMAIN", Kind::Type),
    ("SEQUENCE", Kind::Sequence),
    ("SCHEMA", Kind::Schema),
    ("DATABASE", Kind::Schema),
    ("POLICY", Kind::Policy),
    ("RULE", Kind::Policy),
    ("TASK", Kind::Procedure),
    ("DICTIONARY", Kind::Table),
];
const MODIFIERS: [&str; 45] = [
    "ALGORITHM",
    "ALTER",
    "BITMAP",
    "CLUSTERED",
    "COLUMNSTORE",
    "CONSTRAINT",
    "CURRENT_USER",
    "DEFINER",
    "DYNAMIC",
    "EDITIONABLE",
    "EXTERNAL",
    "FORCE",
    "FOREIGN",
    "FULLTEXT",
    "GLOBAL",
    "HYBRID",
    "ICEBERG",
    "INVOKER",
    "LIVE",
    "LOCAL",
    "MATERIALIZED",
    "MERGE",
    "MULTISET",
    "NO",
    "NOFORCE",
    "NONCLUSTERED",
    "NONEDITIONABLE",
    "OR",
    "PRIMARY",
    "PRIVATE",
    "PUBLIC",
    "RECURSIVE",
    "REPLACE",
    "SECURE",
    "SECURITY",
    "SET",
    "SPATIAL",
    "SQL",
    "STREAMING",
    "TEMP",
    "TEMPORARY",
    "TRANSIENT",
    "UNIQUE",
    "UNLOGGED",
    "VIRTUAL",
];
const BEFORE_NAME: [&str; 7] = [
    "IF",
    "NOT",
    "EXISTS",
    "CONCURRENTLY",
    "ONLY",
    "BODY",
    "ONLINE",
];
const CONSTRAINTS: [&str; 13] = [
    "CONSTRAINT",
    "PRIMARY",
    "FOREIGN",
    "UNIQUE",
    "CHECK",
    "KEY",
    "INDEX",
    "FULLTEXT",
    "SPATIAL",
    "EXCLUDE",
    "LIKE",
    "PERIOD",
    "PROJECTION",
];
const TYPES: [&str; 21] = [
    "bigint",
    "binary",
    "blob",
    "boolean",
    "bytea",
    "char",
    "date",
    "datetime",
    "decimal",
    "int",
    "integer",
    "json",
    "jsonb",
    "numeric",
    "nvarchar",
    "smallint",
    "text",
    "timestamp",
    "uuid",
    "varbinary",
    "varchar",
];
const AFTER_TABLES: [&str; 14] = [
    "WHERE",
    "GROUP",
    "ORDER",
    "HAVING",
    "LIMIT",
    "UNION",
    "EXCEPT",
    "INTERSECT",
    "SELECT",
    "SET",
    "WINDOW",
    "VALUES",
    "RETURNING",
    "QUALIFY",
];
const FROM_IS_PART: [&str; 5] = ["EXTRACT", "SUBSTRING", "TRIM", "OVERLAY", "POSITION"];
const DIRECT_BODY: [&str; 13] = [
    "SELECT", "SET", "INSERT", "UPDATE", "DELETE", "WITH", "RETURN", "EXEC", "EXECUTE", "IF",
    "PRINT", "MERGE", "TRUNCATE",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cte {
    pub name: Range<usize>,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Object(Kind),
    Alter,
    Rows,
    Query,
    Other,
}

#[derive(Debug, Clone)]
pub struct Member {
    pub kind: Kind,
    pub name: Range<usize>,
    pub range: Range<usize>,
    pub header_end: usize,
    pub has_body: bool,
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub range: Range<usize>,
    pub what: What,
    pub words: [Option<Range<usize>>; 2],
    pub name: Vec<Range<usize>>,
    pub after_name: usize,
    pub header_end: usize,
    pub columns: Vec<Range<usize>>,
    pub column_count: usize,
    pub has_select: bool,
    pub rows: usize,
    pub tables: Vec<Range<usize>>,
    pub ctes: Vec<Cte>,
    pub members: Vec<Member>,
    pub is_specification: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum With {
    None,
    Name,
    AfterName,
    Columns,
    As,
    Body(usize),
}

pub struct Scanner<'a> {
    lexer: Lexer<'a>,
    has_separators: bool,
    has_go: bool,
}

struct Reader<'s, 'a> {
    lexer: &'s mut Lexer<'a>,
    has_separators: bool,
    has_go: bool,

    head: Vec<(Token, Range<usize>)>,
    start: Option<usize>,
    end: usize,
    what: What,
    object: Option<Range<usize>>,
    name: Vec<Range<usize>>,
    after_name: Option<usize>,
    header_end: Option<usize>,
    before: Option<(Token, Range<usize>)>,

    parens: Vec<(usize, bool)>,
    counts_blocks: bool,
    blocks: usize,
    had_block: bool,
    is_after_end: bool,
    is_after_begin: bool,
    is_after_as: bool,
    needs_separator: bool,

    columns: Vec<Range<usize>>,
    column_count: usize,
    column: Option<Vec<Range<usize>>>,
    lists_columns: bool,
    has_select: bool,

    counts_rows: bool,
    rows: usize,

    tables: Vec<Range<usize>>,
    table: Option<Range<usize>>,
    wants_table: bool,
    in_from: Option<usize>,

    ctes: Vec<Cte>,
    with: With,
    cte: Cte,
    is_copy_in: bool,
    members: Vec<Member>,
    open: Vec<Routine>,
    is_package_over: bool,
    is_body: bool,
}

struct Routine {
    member: Member,
    had_block: bool,
}

impl<'a> Scanner<'a> {
    pub fn new(text: &'a str) -> Self {
        let is = |wanted: &str| {
            let mut lines = text.lines().map(str::trim);
            lines.any(|line| line.eq_ignore_ascii_case(wanted))
        };
        let has_go = is("go");
        Self {
            lexer: Lexer::new(text),
            has_separators: has_go || is("/"),
            has_go,
        }
    }

    pub fn errors(self) -> Vec<usize> {
        self.lexer.errors
    }

    fn client_command(&mut self) -> bool {
        let Some((token, range)) = self.lexer.peek() else {
            return false;
        };
        if !self.lexer.starts_line(range.start) {
            return false;
        }
        if token == Token::Mark(b'\\') {
            self.lexer.at = range.start;
            self.lexer.skip_line();
            return true;
        }
        if token == Token::Word && self.lexer.is(&range, "DELIMITER") {
            self.lexer.at = range.end;
            let line = self.lexer.skip_line();
            let delimiter = line.split_whitespace().next();
            self.lexer.delimiter = delimiter.filter(|delimiter| *delimiter != ";");
            return true;
        }
        false
    }
}

impl Iterator for Scanner<'_> {
    type Item = Statement;

    fn next(&mut self) -> Option<Statement> {
        loop {
            while self.client_command() {}
            let reader = Reader::new(&mut self.lexer, self.has_separators, self.has_go);
            let (statement, is_over) = reader.read();
            if statement.is_some() || is_over {
                return statement;
            }
        }
    }
}

impl<'s, 'a> Reader<'s, 'a> {
    fn new(lexer: &'s mut Lexer<'a>, has_separators: bool, has_go: bool) -> Self {
        Self {
            end: lexer.at,
            lexer,
            has_separators,
            has_go,
            head: Vec::new(),
            start: None,
            what: What::Other,
            object: None,
            name: Vec::new(),
            after_name: None,
            header_end: None,
            before: None,
            parens: Vec::new(),
            counts_blocks: false,
            blocks: 0,
            had_block: false,
            is_after_end: false,
            is_after_begin: false,
            is_after_as: false,
            needs_separator: false,
            columns: Vec::new(),
            column_count: 0,
            column: None,
            lists_columns: false,
            has_select: false,
            counts_rows: false,
            rows: 0,
            tables: Vec::new(),
            table: None,
            wants_table: false,
            in_from: None,
            ctes: Vec::new(),
            with: With::None,
            cte: Cte::default(),
            is_copy_in: false,
            members: Vec::new(),
            open: Vec::new(),
            is_package_over: false,
            is_body: false,
        }
    }

    fn read(mut self) -> (Option<Statement>, bool) {
        let mut is_over = false;
        loop {
            let at = self.lexer.at;
            let Some((token, range)) = self.lexer.next() else {
                is_over = true;
                break;
            };
            self.settle_block(token, &range);
            match token {
                Token::Separator => break,
                Token::Delimiter => {
                    if self.start.is_none() {
                        continue;
                    }
                    self.close_routine(range.end);
                    if self.lexer.delimiter.is_some() || !self.goes_on() {
                        self.end = range.end;
                        break;
                    }
                }
                _ => {
                    if self.start.is_some() && self.starts_another(token, &range) {
                        self.lexer.at = at;
                        break;
                    }
                }
            }
            if token == Token::Text && self.is_first(&["DO"]) {
                self.lexer.enter_body(&range);
            }
            self.start.get_or_insert(range.start);
            self.end = range.end;
            self.take(token, &range);
            if self.head.len() < MAX_HEAD {
                self.head.push((token, range.clone()));
            }
            self.before = Some((token, range));
        }
        self.finish_table();
        self.finish_column();
        if let Some((open, _)) = self.parens.first() {
            self.lexer.errors.push(*open);
        }
        if self.is_copy_in {
            self.copied_rows();
        }
        (self.statement(), is_over)
    }

    fn is_package(&self) -> bool {
        self.what == What::Object(Kind::Package) && self.header_end.is_some()
    }

    fn close_routine(&mut self, end: usize) {
        if self.blocks > 0 {
            return;
        }
        let is_over = |routine: &mut Routine| routine.had_block || !routine.member.has_body;
        if let Some(mut routine) = self.open.pop_if(is_over)
            && self.open.is_empty()
        {
            routine.member.range.end = end;
            self.members.push(routine.member);
        }
    }

    fn take_member(&mut self, token: Token, range: &Range<usize>) {
        if !self.is_package() || self.blocks > 0 || !self.parens.is_empty() {
            return;
        }
        if let Some(routine) = self.open.last_mut() {
            let member = &mut routine.member;
            let is_name = matches!(token, Token::Word | Token::Quoted);
            if member.name.is_empty() && is_name {
                member.name = range.clone();
                return;
            }
            if token == Token::Word && self.lexer.is_any(range, &["IS", "AS"]) && !member.has_body {
                member.has_body = true;
                member.header_end = range.start;
                return;
            }
            if !member.has_body {
                member.header_end = range.end;
            }
        }
        if token != Token::Word {
            return;
        }
        let kinds = [("FUNCTION", Kind::Function), ("PROCEDURE", Kind::Procedure)];
        let kind = kinds.iter().find(|(word, _)| self.lexer.is(range, word));
        if let Some((_, kind)) = kind
            && self.lexer.starts_line(range.start)
        {
            let member = Member {
                kind: *kind,
                name: range.start..range.start,
                range: range.clone(),
                header_end: range.end,
                has_body: false,
            };
            self.open.push(Routine {
                member,
                had_block: false,
            });
        } else if self.lexer.is(range, "END") && self.open.is_empty() {
            self.is_package_over = true;
        }
    }

    fn goes_on(&self) -> bool {
        if self.is_package() {
            return !self.is_package_over;
        }
        self.blocks > 0 || (self.needs_separator && self.has_separators)
    }

    fn settle_block(&mut self, token: Token, range: &Range<usize>) {
        if std::mem::take(&mut self.is_after_begin) {
            let is_transaction = token == Token::Word
                && self.lexer.is_any(
                    range,
                    &[
                        "TRAN",
                        "TRANSACTION",
                        "WORK",
                        "DISTRIBUTED",
                        "IMMEDIATE",
                        "DEFERRED",
                        "EXCLUSIVE",
                    ],
                );
            if is_transaction || token == Token::Delimiter || token == Token::Separator {
                self.blocks = self.blocks.saturating_sub(1);
            }
        }
        if std::mem::take(&mut self.is_after_end) {
            let names_other = token == Token::Word
                && self
                    .lexer
                    .is_any(range, &["IF", "LOOP", "WHILE", "REPEAT", "FOR"]);
            if !names_other {
                self.blocks = self.blocks.saturating_sub(1);
            }
        }
    }

    fn first_word(&self) -> Option<&Range<usize>> {
        let mut words = self.head.iter();
        words
            .find(|(token, _)| *token == Token::Word)
            .map(|(_, range)| range)
    }

    fn is_first(&self, words: &[&str]) -> bool {
        self.first_word()
            .is_some_and(|word| self.lexer.is_any(word, words))
    }

    fn follows(&self, words: &[&str]) -> bool {
        let before = self.before.as_ref();
        before
            .is_some_and(|(token, range)| *token == Token::Word && self.lexer.is_any(range, words))
    }

    fn starts_another(&self, token: Token, range: &Range<usize>) -> bool {
        let starts = ["CREATE", "INSERT", "ALTER", "DROP"];
        let is_guard = self.is_first(&["IF", "DO"]);
        let ends_guarded = !self.counts_blocks
            && self.is_first(&["CREATE", "ALTER"])
            && self.lexer.is(range, "END")
            && self.blocks == 0;
        if token == Token::Word && ends_guarded && self.parens.is_empty() && !self.has_select {
            return self.lexer.starts_line(range.start);
        }
        if token != Token::Word
            || self.lexer.delimiter.is_some()
            || !self.parens.is_empty()
            || (self.goes_on() && !is_guard)
            || !self.lexer.is_any(range, &starts)
            || !self.lexer.starts_line(range.start)
            || self.head.iter().all(|(token, _)| *token == Token::Template)
            || self.is_first(&["WITH", "EXPLAIN", "MERGE"])
            || (!is_guard
                && self.follows(&["AS", "THEN", "DO", "INSTEAD", "ALSO", "BEGIN", "ELSE"]))
            || matches!(self.before, Some((Token::Mark(b',' | b'.' | b':'), _)))
        {
            return false;
        }
        let is_open_routine = self.counts_blocks && !self.had_block && !is_guard;
        let Some((Token::Word, next)) = self.lexer.peek() else {
            return !is_open_routine && self.lexer.is(range, "INSERT");
        };
        let is_object = |word: &Range<usize>| {
            let mut objects = OBJECTS.iter();
            objects.any(|(object, _)| self.lexer.is(word, object))
        };
        match () {
            () if self.lexer.is(range, "CREATE") => {
                is_object(&next)
                    || self.lexer.is_any(
                        &next,
                        &[
                            "OR",
                            "UNIQUE",
                            "TEMP",
                            "TEMPORARY",
                            "UNLOGGED",
                            "MATERIALIZED",
                            "EXTENSION",
                            "EXTERNAL",
                            "CLUSTERED",
                            "NONCLUSTERED",
                            "DEFINER",
                            "ROLE",
                            "USER",
                        ],
                    )
            }
            () if is_open_routine => false,
            () if self.lexer.is(range, "INSERT") => {
                !matches!(self.what, What::Object(Kind::Policy))
            }
            () => is_object(&next),
        }
    }

    fn take(&mut self, token: Token, range: &Range<usize>) {
        self.classify(token, range);
        self.take_member(token, range);
        self.take_cte(token, range);
        self.take_table(token, range);
        self.take_column(token, range);
        match token {
            Token::Mark(b'(') => {
                if self.counts_rows && self.parens.is_empty() {
                    self.rows += 1;
                }
                let is_part = self.follows(&FROM_IS_PART);
                self.parens.push((range.start, is_part));
            }
            Token::Mark(b')') => {
                self.parens.pop();
            }
            Token::Word => self.take_word(range),
            _ => {}
        }
        if token != Token::Word || !self.lexer.is_any(range, &["AS", "IS"]) {
            self.is_after_as = false;
        }
    }

    fn take_word(&mut self, range: &Range<usize>) {
        let is_outside = self.parens.is_empty();
        if self.is_after_as && is_outside && !self.needs_separator {
            let is_direct = self.lexer.is_any(range, &DIRECT_BODY);
            let is_declared = !is_direct
                && !self
                    .lexer
                    .is_any(range, &["BEGIN", "LANGUAGE", "EXTERNAL", "AS"]);
            let is_routine = matches!(self.what, What::Object(Kind::Function | Kind::Procedure));
            self.needs_separator =
                is_routine && ((is_direct && self.has_go) || (is_declared && !self.has_go));
        }
        if self.counts_blocks {
            let is_end = self.lexer.is(range, "END");
            if is_end {
                self.is_after_end = true;
            } else if self.lexer.is(range, "BEGIN") {
                self.blocks += 1;
                self.had_block = true;
                if let Some(routine) = self.open.last_mut() {
                    routine.had_block = true;
                }
                self.is_after_begin = true;
            } else if self.lexer.is(range, "CASE") && !self.follows(&["END"]) {
                self.blocks += 1;
            }
        }
        if is_outside && self.lexer.is_any(range, &["AS", "IS"]) {
            self.is_after_as = true;
        }
        if is_outside && self.lexer.is(range, "SELECT") {
            self.has_select = true;
        }
        if self.what == What::Rows && is_outside {
            if self.lexer.is_any(range, &["VALUES", "VALUE"]) {
                self.counts_rows = self.rows == 0;
            } else if self
                .lexer
                .is_any(range, &["ON", "RETURNING", "AS", "SELECT"])
            {
                self.counts_rows = false;
            }
        }
        if self.is_first(&["COPY"]) && self.follows(&["FROM"]) && self.lexer.is(range, "stdin") {
            self.is_copy_in = true;
        }
    }

    fn classify(&mut self, token: Token, range: &Range<usize>) {
        if self.after_name.is_some() {
            self.end_header(token, range);
            return;
        }
        if !self.name.is_empty() {
            let is_dot = token == Token::Mark(b'.');
            let is_after_dot = matches!(self.before, Some((Token::Mark(b'.'), _)));
            if is_dot {
                return;
            }
            if is_after_dot && matches!(token, Token::Word | Token::Quoted | Token::Template) {
                self.name.push(range.clone());
                return;
            }
            self.after_name = Some(range.start);
            self.lists_columns = self.what == What::Object(Kind::Table)
                && token == Token::Mark(b'(')
                && self.parens.is_empty();
            self.end_header(token, range);
            return;
        }
        if self.object.is_some() {
            let is_before = token == Token::Word && self.lexer.is_any(range, &BEFORE_NAME);
            self.is_body |= token == Token::Word && self.lexer.is(range, "BODY");
            let is_name = matches!(token, Token::Word | Token::Quoted | Token::Template);
            if token == Token::Word && self.lexer.is(range, "ON") {
                self.after_name = Some(range.start);
            } else if is_name && !is_before {
                self.name.push(range.clone());
            }
            return;
        }
        if self.what == What::Rows
            && self.parens.is_empty()
            && matches!(token, Token::Quoted | Token::Template)
        {
            self.name.push(range.clone());
            return;
        }
        if token != Token::Word || !self.parens.is_empty() {
            return;
        }
        let Some(first) = self.first_word().cloned() else {
            self.start_with(range);
            return;
        };
        if self.head.len() >= MAX_HEAD - 1 {
            return;
        }
        if self.lexer.is_any(&first, &["CREATE", "ALTER"]) {
            let mut objects = OBJECTS.iter();
            let object = objects.find(|(object, _)| self.lexer.is(range, object));
            let Some((_, kind)) = object else {
                let is_value = matches!(self.before, Some((Token::Mark(b'='), _)))
                    || self.lexer.text[range.clone()].starts_with('@');
                if !is_value && !self.lexer.is_any(range, &MODIFIERS) {
                    self.after_name = Some(range.start);
                }
                return;
            };
            let is_create = self.lexer.is(&first, "CREATE");
            if is_create || *kind == Kind::Table {
                self.object = Some(range.clone());
                self.what = if is_create {
                    What::Object(*kind)
                } else {
                    What::Alter
                };
                self.counts_blocks = is_create
                    && matches!(
                        kind,
                        Kind::Function
                            | Kind::Procedure
                            | Kind::Package
                            | Kind::Trigger
                            | Kind::Event
                            | Kind::Type
                    );
            } else if self
                .lexer
                .is_any(range, &["FUNCTION", "PROCEDURE", "PROC", "TRIGGER"])
            {
                self.object = Some(range.clone());
                self.what = What::Object(*kind);
                self.counts_blocks = true;
            } else if *kind == Kind::View {
                self.object = Some(range.clone());
                self.what = What::Object(*kind);
            }
        } else if self.what == What::Rows
            && self.lexer.is_any(
                range,
                &["INTO", "TABLE", "IGNORE", "OVERWRITE", "OR", "REPLACE"],
            )
        {
            self.name.clear();
        } else if self.what == What::Rows {
            self.name.push(range.clone());
        }
    }

    fn start_with(&mut self, word: &Range<usize>) {
        if self.lexer.is_any(word, &["INSERT", "REPLACE", "COPY"]) {
            self.what = What::Rows;
        } else if self.lexer.is_any(
            word,
            &[
                "SELECT", "WITH", "UPDATE", "DELETE", "MERGE", "EXPLAIN", "FROM", "TABLE",
            ],
        ) {
            self.what = What::Query;
        } else if self
            .lexer
            .is_any(word, &["BEGIN", "IF", "WHILE", "DECLARE"])
        {
            self.counts_blocks = true;
            self.needs_separator = self.lexer.is(word, "DECLARE") && !self.has_go;
        }
    }

    fn end_header(&mut self, token: Token, range: &Range<usize>) {
        if self.header_end.is_some() {
            return;
        }
        let is_end = match self.what {
            What::Object(Kind::Table) => {
                token == Token::Mark(b'(')
                    || (token == Token::Word && self.lexer.is_any(range, &["AS", "SELECT"]))
            }
            What::Object(Kind::View) => token == Token::Word && self.lexer.is(range, "AS"),
            What::Object(
                Kind::Function
                | Kind::Procedure
                | Kind::Trigger
                | Kind::Package
                | Kind::Event
                | Kind::Macro,
            ) => {
                let words = ["AS", "IS", "BEGIN", "LANGUAGE", "EXECUTE", "DO", "RETURN"];
                self.parens.is_empty()
                    && (token == Token::Text
                        || (token == Token::Word && self.lexer.is_any(range, &words)))
            }
            _ => false,
        };
        if is_end {
            self.header_end = Some(range.start);
        }
    }

    fn take_cte(&mut self, token: Token, range: &Range<usize>) {
        let is_word = |word: &str| token == Token::Word && self.lexer.is(range, word);
        let is_name = matches!(token, Token::Word | Token::Quoted);
        self.with = match self.with {
            With::None if is_word("WITH") && self.may_hold_ctes() => With::Name,
            With::None => With::None,
            With::Name if is_word("RECURSIVE") => With::Name,
            With::Name if is_name => {
                self.cte.name = range.clone();
                With::AfterName
            }
            With::AfterName if is_word("AS") => With::As,
            With::AfterName if token == Token::Mark(b'(') => With::Columns,
            With::Columns if token == Token::Mark(b')') => With::AfterName,
            With::Columns => With::Columns,
            With::As if is_word("NOT") || is_word("MATERIALIZED") => With::As,
            With::As if token == Token::Mark(b'(') => With::Body(self.parens.len()),
            With::Body(depth) => {
                let is_closed = token == Token::Mark(b')') && self.parens.len() == depth + 1;
                if self.parens.len() <= depth && token == Token::Mark(b',') {
                    With::Name
                } else if self.parens.len() > depth || is_closed {
                    if is_closed {
                        self.ctes.push(Cte {
                            name: self.cte.name.clone(),
                            range: self.cte.name.start..range.end,
                        });
                    }
                    With::Body(depth)
                } else {
                    With::None
                }
            }
            _ => With::None,
        };
    }

    fn may_hold_ctes(&self) -> bool {
        self.ctes.is_empty()
            && matches!(
                self.what,
                What::Query | What::Rows | What::Object(Kind::View | Kind::Table)
            )
            && self.parens.len() <= 1
    }

    fn take_table(&mut self, token: Token, range: &Range<usize>) {
        if !matches!(self.what, What::Query | What::Object(Kind::View)) && !self.has_select {
            return;
        }
        let depth = self.parens.len();
        let is_name = matches!(token, Token::Word | Token::Quoted | Token::Template);
        if let Some(table) = &mut self.table {
            let is_after_dot = matches!(self.before, Some((Token::Mark(b'.'), _)));
            if token == Token::Mark(b'.') || (is_name && is_after_dot) {
                table.end = range.end;
                return;
            }
            if token == Token::Mark(b'(') && !self.is_first(&["INSERT"]) {
                self.table = None;
            }
            self.finish_table();
        }
        if std::mem::take(&mut self.wants_table) && is_name {
            if self
                .lexer
                .is_any(range, &["LATERAL", "ONLY", "TABLE", "SET"])
            {
                self.wants_table = !self.lexer.is(range, "SET");
            } else {
                self.table = Some(range.clone());
            }
            return;
        }
        if token == Token::Mark(b',') && self.in_from == Some(depth) {
            self.wants_table = true;
        } else if token == Token::Mark(b')') && self.in_from.is_some_and(|from| from >= depth) {
            self.in_from = None;
        }
        if token != Token::Word {
            return;
        }
        let is_from = self.lexer.is(range, "FROM")
            && !self.follows(&["DISTINCT"])
            && !self.parens.last().is_some_and(|(_, is_part)| *is_part);
        if is_from {
            self.in_from = Some(depth);
        } else if self.lexer.is_any(range, &AFTER_TABLES) && self.in_from == Some(depth) {
            self.in_from = None;
        }
        let is_update = self.lexer.is(range, "UPDATE")
            && self
                .before
                .as_ref()
                .is_none_or(|(token, _)| *token == Token::Mark(b')'));
        self.wants_table =
            is_from || is_update || self.lexer.is(range, "JOIN") || self.is_merge_target(range);
    }

    fn is_merge_target(&self, range: &Range<usize>) -> bool {
        self.lexer.is(range, "INTO") && self.follows(&["MERGE"])
            || self.lexer.is(range, "USING") && self.is_first(&["MERGE"])
    }

    fn finish_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let name = &self.lexer.text[table.clone()];
        let is_known = |other: &Range<usize>| {
            let other = &self.lexer.text[other.clone()];
            other.eq_ignore_ascii_case(name)
        };
        let is_own = self.ctes.iter().any(|cte| is_known(&cte.name))
            || (self.with != With::None && is_known(&self.cte.name));
        if !is_own && self.tables.len() < MAX_TABLES && !self.tables.iter().any(is_known) {
            self.tables.push(table);
        }
    }

    fn take_column(&mut self, token: Token, range: &Range<usize>) {
        if !self.lists_columns {
            return;
        }
        let depth = self.parens.len();
        match token {
            Token::Mark(b'(') if depth == 0 && self.column.is_none() => {
                self.column = Some(Vec::new());
            }
            Token::Mark(b',') if depth == 1 => {
                self.finish_column();
                self.column = Some(Vec::new());
            }
            Token::Mark(b')') if depth == 1 => {
                self.finish_column();
                self.lists_columns = false;
            }
            _ => {
                if let Some(column) = &mut self.column
                    && depth == 1
                    && column.len() < 3
                {
                    column.push(range.clone());
                }
            }
        }
    }

    fn finish_column(&mut self) {
        let Some(column) = self.column.take() else {
            return;
        };
        let Some(first) = column.first() else { return };
        let is_quoted = self.lexer.text[first.clone()].starts_with(['"', '`', '[']);
        let is_type = column
            .get(1)
            .is_some_and(|second| self.lexer.is_any(second, &TYPES));
        let is_select = self.lexer.is_any(first, &["SELECT", "WITH"]);
        let is_constraint = self.lexer.is_any(first, &CONSTRAINTS) && !is_type;
        if !is_quoted && (is_select || is_constraint) {
            return;
        }
        self.column_count += 1;
        if self.columns.len() < MAX_COLUMNS {
            self.columns.push(first.clone());
        }
    }

    fn copied_rows(&mut self) {
        self.lexer.skip_line();
        self.lexer.at = (self.lexer.at + 1).min(self.lexer.text.len());
        while self.lexer.at < self.lexer.text.len() {
            let line = self.lexer.skip_line();
            self.end = self.lexer.at;
            self.lexer.at = (self.lexer.at + 1).min(self.lexer.text.len());
            if line.trim_end() == "\\." {
                return;
            }
            self.rows += 1;
        }
    }

    fn statement(self) -> Option<Statement> {
        let start = self.start?;
        let mut words = self.head.iter();
        let mut word = || {
            let word = words.find(|(token, _)| *token == Token::Word);
            word.map(|(_, range)| range.clone())
        };
        let words = [word(), word()];
        let after_name = self.after_name.unwrap_or(self.end);
        Some(Statement {
            range: start..self.end,
            what: self.what,
            words,
            name: self.name,
            after_name,
            header_end: self.header_end.unwrap_or(self.end),
            columns: self.columns,
            column_count: self.column_count,
            has_select: self.has_select,
            rows: self.rows,
            tables: self.tables,
            ctes: self.ctes,
            members: self.members,
            is_specification: self.what == What::Object(Kind::Package) && !self.is_body,
        })
    }
}
