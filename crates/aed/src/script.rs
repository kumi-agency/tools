use serde::{Deserialize, Serialize};

use crate::patch;
use crate::problem::Problem;

pub const DEFAULT_MARK: &str = "@@";

pub type Body = Vec<String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    Exactly(usize),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Only,
    Path(String),
    Every,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Lines(usize, usize),
    Symbol(String, Option<usize>),
    Below(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub count: Count,
    pub scope: Option<Scope>,
    pub text: Body,
    pub is_whole: bool,
    pub is_last: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Set,
    Text,
    Add,
    Delete,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Text => "text",
            Self::Add => "add",
            Self::Delete => "delete",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    End,
    Before(Named),
    After(Named),
    Into(Named),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Replace(Search, Body),
    Regex(Search, Body),
    Delete(Search),
    Before(Search, Body),
    After(Search, Body),
    Block {
        scope: Option<Scope>,
        first: Body,
        last: Body,
        new: Body,
    },
    Lines {
        start: usize,
        end: usize,
        first: Body,
        last: Option<Body>,
        new: Body,
    },
    Symbol {
        name: String,
        line: Option<usize>,
        new: Body,
    },
    Move {
        what: Named,
        to: Option<String>,
        place: Place,
    },
    Append(Body),
    Create(Body),
    Write(Body),
    Section {
        scope: Option<Scope>,
        level: usize,
        title: String,
        new: Body,
    },
    Json(Action, String, Body),
    Xcstrings {
        language: String,
        key: String,
        value: Body,
    },
    Xml(Action, String, Body),
    Refused(String),
}

impl Op {
    pub fn keyword(&self) -> &'static str {
        match self {
            Self::Replace(..) => "replace",
            Self::Regex(..) => "regex",
            Self::Delete(..) => "delete",
            Self::Before(..) => "before",
            Self::After(..) => "after",
            Self::Block { .. } => "block",
            Self::Lines { .. } => "lines",
            Self::Symbol { .. } => "symbol",
            Self::Move { .. } => "move",
            Self::Append(..) => "append",
            Self::Create(..) => "create",
            Self::Write(..) => "write",
            Self::Section { .. } => "section",
            Self::Json(..) => "json",
            Self::Xcstrings { .. } => "xcstrings",
            Self::Xml(..) => "xml",
            Self::Refused(..) => "patch",
        }
    }

    pub fn new_text(&self) -> Option<&Body> {
        match self {
            Self::Replace(_, new)
            | Self::Before(_, new)
            | Self::After(_, new)
            | Self::Append(new)
            | Self::Create(new)
            | Self::Write(new) => Some(new),
            Self::Block { new, .. }
            | Self::Lines { new, .. }
            | Self::Symbol { new, .. }
            | Self::Section { new, .. } => Some(new),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Form {
    pub is_whole: bool,
    pub is_last: bool,
    pub headers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    pub keyword: String,
    pub argument: String,
    pub parts: Vec<(String, Body)>,
    #[serde(default)]
    pub form: Form,
}

impl Written {
    pub fn new(keyword: &str, argument: &str) -> Self {
        Self {
            keyword: keyword.to_owned(),
            argument: argument.to_owned(),
            parts: vec![(String::new(), Body::new())],
            form: Form::default(),
        }
    }

    pub fn replacement(old: Body, new: Body) -> Self {
        Self {
            keyword: "replace".to_owned(),
            argument: String::new(),
            parts: vec![(String::new(), old), ("with".to_owned(), new)],
            form: Form {
                is_whole: true,
                ..Form::default()
            },
        }
    }

    pub fn part(&self, name: &str) -> Option<&Body> {
        let mut parts = self.parts.iter();
        parts.find(|(other, _)| other == name).map(|(_, body)| body)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub index: usize,
    pub line: usize,
    pub target: Target,
    pub op: Op,
    pub written: Written,
}

#[derive(Debug)]
pub struct Draft {
    pub number: Option<usize>,
    pub line: usize,
    pub target: Target,
    pub written: Written,
}

#[derive(Debug, Default)]
pub struct Input {
    pub edits: Vec<Edit>,
    pub problems: Vec<Problem>,
    pub broken: Option<Vec<usize>>,
    pub paths: Vec<String>,
}

pub const KEYWORDS: [&str; 15] = [
    "replace",
    "regex",
    "delete",
    "before",
    "after",
    "block",
    "lines",
    "symbol",
    "move",
    "append",
    "create",
    "section",
    "json",
    "xcstrings",
    "xml",
];
pub const PARTS: [&str; 3] = ["with", "insert", "to"];
const CORRECTIONS: [&str; 2] = ["edit", "drop"];

pub fn check_mark(mark: &str) -> Result<(), Problem> {
    if mark.is_empty() || mark.contains(char::is_whitespace) {
        return Err(Problem::usage(
            "--mark needs one word without spaces, such as '%%'",
        ));
    }
    Ok(())
}

pub fn parse(input: &str, mark: &str) -> Input {
    let mut parser = Parser::new(mark, false);
    parser.read(input);
    let mut found = Input {
        broken: (!parser.has_stray_mistake).then_some(parser.broken),
        problems: parser.problems,
        edits: Vec::new(),
        paths: parser.paths,
    };
    for (index, draft) in parser.drafts {
        match finish(&draft.written, mark) {
            Ok(op) => found.edits.push(Edit {
                index,
                line: draft.line,
                target: draft.target,
                op,
                written: draft.written,
            }),
            Err(message) => {
                let problem = Problem::usage(message).at_input(draft.line);
                found.problems.push(problem.of_edit(index));
                if let Some(broken) = &mut found.broken {
                    broken.push(index);
                }
            }
        }
    }
    found.problems.sort_by_key(|problem| problem.input_line);
    if parser.count == 0 && found.problems.is_empty() {
        let message = format!("no edits in the input: it needs a line such as '{mark} replace'");
        found.problems.push(Problem::usage(message));
        found.broken = None;
    }
    found
}

#[derive(Debug, Default)]
pub struct Corrections {
    pub drafts: Vec<Draft>,
    pub dropped: Vec<(usize, usize)>,
}

pub fn parse_corrections(input: &str, mark: &str) -> Result<Corrections, Vec<Problem>> {
    let mut parser = Parser::new(mark, true);
    parser.read(input);
    if !parser.problems.is_empty() {
        return Err(parser.problems);
    }
    Ok(Corrections {
        drafts: parser.drafts.into_iter().map(|(_, draft)| draft).collect(),
        dropped: parser.dropped,
    })
}

struct Block {
    line: usize,
    old: Body,
    new: Option<Body>,
}

struct Open {
    line: usize,
    written: Written,
    is_broken: bool,
}

struct Parser<'a> {
    mark: &'a str,
    is_retry: bool,
    target: Target,
    is_target_used: bool,
    open: Option<Open>,
    block: Option<Block>,
    loose: Vec<(usize, &'a str)>,
    is_after_block: bool,
    number: Option<(usize, usize)>,
    drafts: Vec<(usize, Draft)>,
    dropped: Vec<(usize, usize)>,
    count: usize,
    broken: Vec<usize>,
    has_stray_mistake: bool,
    problems: Vec<Problem>,
    paths: Vec<String>,
}

fn is_fence(line: &str, sign: char, word: &str) -> bool {
    let rest = line.trim_end().trim_start_matches(sign);
    let count = line.trim_end().len() - rest.len();
    (5..=9).contains(&count) && rest.trim_start() == word && (word.is_empty() || rest != word)
}

pub fn holds_block(text: &Body) -> bool {
    let has = |sign: char, word: &str| text.iter().any(|line| is_fence(line, sign, word));
    has('<', "SEARCH") && has('>', "REPLACE")
}

impl<'a> Parser<'a> {
    fn new(mark: &'a str, is_retry: bool) -> Self {
        Self {
            mark,
            is_retry,
            target: Target::Only,
            is_target_used: false,
            open: None,
            block: None,
            loose: Vec::new(),
            is_after_block: false,
            number: None,
            drafts: Vec::new(),
            dropped: Vec::new(),
            count: 0,
            broken: Vec::new(),
            has_stray_mistake: false,
            problems: Vec::new(),
            paths: Vec::new(),
        }
    }

    fn read(&mut self, input: &'a str) {
        let input = input.strip_suffix('\n').unwrap_or(input);
        let lines = input.split('\n');
        let lines = lines.map(|line| line.strip_suffix('\r').unwrap_or(line));
        let lines: Vec<&str> = lines.collect();
        if patch::is_patch(&lines) {
            return self.patch(&lines, 0);
        }
        let mut next = 0;
        while let Some(line) = lines.get(next) {
            if self.number.is_some() && self.open.is_none() && patch::is_patch(&[line]) {
                next = self.patch_part(&lines, next);
                continue;
            }
            self.line(next + 1, line);
            next += 1;
        }
        if let Some(block) = self.block.take() {
            self.fail_block(block.line, "has no '>>>>>>> REPLACE' at its end");
        }
        self.close();
        self.end_loose();
        self.end_number();
    }

    fn patch_part(&mut self, lines: &[&str], start: usize) -> usize {
        let is_correction = |line: &&str| {
            let word = line.strip_prefix(self.mark).map(str::trim_start);
            let word = word.and_then(|rest| rest.split(' ').next());
            word.is_some_and(|word| CORRECTIONS.contains(&word))
        };
        let length = lines[start..].iter().position(is_correction);
        let end = length.map_or(lines.len(), |length| start + length);
        self.patch(&lines[start..end], start);
        end
    }

    fn patch(&mut self, lines: &[&str], before: usize) {
        for item in patch::parse(lines) {
            let line = before + item.line;
            self.paths.extend(item.path.clone());
            match item.found {
                Ok(written) => {
                    self.target = item.path.map_or(Target::Only, Target::Path);
                    self.add(line, written);
                }
                Err(message) if item.is_edit => {
                    self.count += 1;
                    self.broken.push(self.count);
                    let problem = Problem::usage(message).at_input(line);
                    self.problems.push(problem.of_edit(self.count));
                }
                Err(message) => self.stray(line, message),
            }
        }
    }

    fn path(&mut self, path: &str) -> Target {
        self.paths.push(path.to_owned());
        Target::Path(path.to_owned())
    }

    fn add(&mut self, line: usize, written: Written) {
        self.count += 1;
        self.is_target_used = true;
        let draft = Draft {
            number: self.number.take().map(|(_, number)| number),
            line,
            target: self.target.clone(),
            written,
        };
        self.drafts.push((self.count, draft));
    }

    fn stray(&mut self, line: usize, message: String) {
        self.has_stray_mistake = true;
        self.problems.push(Problem::usage(message).at_input(line));
    }

    fn fail(&mut self, line: usize, message: String) {
        let Some(open) = &mut self.open else {
            return self.stray(line, message);
        };
        open.is_broken = true;
        let problem = Problem::usage(message).at_input(line);
        self.problems.push(problem.of_edit(self.count));
    }

    fn line(&mut self, number: usize, line: &'a str) {
        if self.block.is_some() {
            return self.block_line(number, line);
        }
        let mark = self.mark;
        let directive = match line.strip_prefix(mark) {
            Some("") => "",
            Some(rest) if rest.starts_with(' ') => &rest[1..],
            _ => return self.content(number, line),
        };
        let (word, argument) = directive.split_once(' ').unwrap_or((directive, ""));
        if word == "file" {
            self.close();
            self.end_loose();
            let path = argument.trim();
            self.is_target_used = false;
            self.target = match path {
                "" => {
                    self.fail(number, format!("'{mark} file' needs a path"));
                    Target::Only
                }
                "*" => Target::Every,
                path => self.path(path),
            };
        } else if self.is_retry && CORRECTIONS.contains(&word) {
            self.close();
            self.end_loose();
            self.end_number();
            self.correction(number, word, argument);
        } else if KEYWORDS.contains(&word) {
            self.close();
            self.end_loose();
            self.count += 1;
            self.open = Some(Open {
                line: number,
                written: Written::new(word, argument),
                is_broken: false,
            });
        } else if PARTS.contains(&word) && argument.trim().is_empty() {
            self.part(number, word);
        } else {
            self.fail(number, self.unknown(word, argument));
        }
    }

    fn correction(&mut self, line: usize, word: &str, argument: &str) {
        let mark = self.mark;
        let edit = match argument.trim().parse() {
            Ok(edit) if edit > 0 => edit,
            _ => {
                let message = format!("'{mark} {word}' needs the number of an edit");
                return self.stray(line, message);
            }
        };
        let is_known = |known: &usize| *known == edit;
        let given = self.drafts.iter().filter_map(|(_, draft)| draft.number);
        let dropped = self.dropped.iter().map(|(_, dropped)| *dropped);
        if given.chain(dropped).any(|known| is_known(&known)) {
            let message = format!(
                "edit {edit} was given already; to add one more edit, give it a number that is not in use"
            );
            return self.stray(line, message);
        }
        if word == "drop" {
            self.dropped.push((line, edit));
            return;
        }
        self.number = Some((line, edit));
        if self.is_target_used {
            self.target = Target::Only;
        }
    }

    fn end_number(&mut self) {
        if let Some((line, edit)) = self.number.take() {
            let mark = self.mark;
            self.stray(line, format!(
                "'{mark} edit {edit}' has no edit below it; to leave the edit out, use '{mark} drop {edit}'"
            ));
        }
    }

    fn content(&mut self, number: usize, line: &'a str) {
        if let Some(open) = &mut self.open {
            let (_, body) = open
                .written
                .parts
                .last_mut()
                .expect("there is a first part");
            body.push(line.to_owned());
        } else if is_fence(line, '<', "SEARCH") {
            self.start_block(number);
        } else if !line.trim().is_empty() {
            self.loose.push((number, line));
        }
    }

    fn start_block(&mut self, number: usize) {
        let is_marker = |line: &str| line.trim_start().starts_with("```");
        let mut loose = std::mem::take(&mut self.loose);
        loose.retain(|(_, line)| !is_marker(line));
        if let Some((_, line)) = loose.pop() {
            let path = line.trim().trim_start_matches('#').trim_end_matches(':');
            let path = path.trim().trim_matches(['`', '*']);
            self.target = self.path(path);
            self.is_target_used = false;
        }
        self.loose = loose;
        self.end_loose();
        self.block = Some(Block {
            line: number,
            old: Body::new(),
            new: None,
        });
    }

    fn block_line(&mut self, number: usize, line: &str) {
        let Some(block) = &mut self.block else {
            return;
        };
        let start = block.line;
        let is_divider = is_fence(line, '=', "");
        match &mut block.new {
            None if is_divider => block.new = Some(Body::new()),
            None if !is_fence(line, '>', "REPLACE") => block.old.push(line.to_owned()),
            None => {
                self.block = None;
                self.fail_block(start, "has no '=======' between the old and the new text");
            }
            Some(_) if is_divider => {
                self.block = None;
                let message = format!(
                    "has another line of '=' at input line {number}, so it is not clear where the old text ends; use '{} replace' instead",
                    self.mark
                );
                self.fail_block(start, &message);
            }
            Some(new) if is_fence(line, '>', "REPLACE") => {
                let (old, new) = (std::mem::take(&mut block.old), std::mem::take(new));
                self.block = None;
                self.is_after_block = true;
                let written = if old.iter().all(|line| line.trim().is_empty()) {
                    let mut written = Written::new("create", "");
                    written.parts[0].1 = new;
                    written
                } else {
                    Written::replacement(old, new)
                };
                self.add(start, written);
            }
            Some(new) => new.push(line.to_owned()),
        }
    }

    fn fail_block(&mut self, line: usize, message: &str) {
        self.count += 1;
        self.broken.push(self.count);
        let message = format!("the SEARCH block {message}");
        let problem = Problem::usage(message).at_input(line);
        self.problems.push(problem.of_edit(self.count));
        self.number = None;
    }

    fn end_loose(&mut self) {
        let is_after_block = std::mem::take(&mut self.is_after_block);
        let mut loose = std::mem::take(&mut self.loose).into_iter();
        let is_marker = |line: &str| line.trim_start().starts_with("```");
        let stray = loose.find(|(_, line)| !(is_after_block && is_marker(line)));
        if let Some((number, _)) = stray {
            let mark = self.mark;
            let message = format!("content before the first edit, such as '{mark} replace'");
            self.stray(number, message);
        }
    }

    fn part(&mut self, number: usize, word: &'a str) {
        let mark = self.mark;
        if self.open.is_none() && self.is_retry {
            self.end_loose();
            self.count += 1;
            self.open = Some(Open {
                line: number,
                written: Written::new("", ""),
                is_broken: false,
            });
        }
        let Some(open) = &mut self.open else {
            return self.fail(number, format!("'{mark} {word}' without an edit before it"));
        };
        let keyword = open.written.keyword.clone();
        let keyword = keyword.as_str();
        let have = open
            .written
            .parts
            .last()
            .expect("there is a first part")
            .0
            .clone();
        let fits = match keyword {
            "" => !open.written.parts.iter().any(|(other, _)| other == word),
            "replace" | "regex" => have.is_empty() && word == "with",
            "before" | "after" => have.is_empty() && word == "insert",
            "block" => {
                (have.is_empty() && (word == "to" || (word == "with" && self.is_retry)))
                    || (have == "to" && word == "with")
            }
            "lines" => matches!((have.as_str(), word), ("", "to" | "with") | ("to", "with")),
            _ => false,
        };
        if fits {
            open.written.parts.push((word.to_owned(), Body::new()));
            return;
        }
        let after = match have.as_str() {
            "" => format!("'{mark} {keyword}'"),
            have => format!("'{mark} {have}' of '{keyword}'"),
        };
        let expected = match (keyword, have.as_str()) {
            ("replace" | "regex", "") => Some("with"),
            ("before" | "after", "") => Some("insert"),
            ("block", "") => Some("to"),
            ("block" | "lines", "to") => Some("with"),
            _ => None,
        };
        let expected = match expected {
            Some(expected) => format!("; expected '{mark} {expected}'"),
            None => String::new(),
        };
        self.fail(
            number,
            format!(
                "'{mark} {word}' does not belong after {after}{expected}. If this line is content, choose another mark with --mark"
            ),
        );
    }

    fn unknown(&self, word: &str, argument: &str) -> String {
        let mark = self.mark;
        if word.is_empty() {
            return format!(
                "'{mark}' without a keyword. If this line is content, choose another mark with --mark, such as --mark '%%'"
            );
        }
        if CORRECTIONS.contains(&word) {
            return format!("'{mark} {word}' is for 'aed retry', which corrects earlier edits");
        }
        let is_move = |open: &Open| open.written.keyword == "move";
        if ["to", "into"].contains(&word) && self.open.as_ref().is_some_and(is_move) {
            return format!(
                "the place belongs in the line of '{mark} move', as in '{mark} move NAME to PATH after OTHER'"
            );
        }
        let known = KEYWORDS.into_iter().chain(PARTS).chain(["file"]);
        let similar = if PARTS.contains(&word) {
            format!("nothing can follow '{mark} {word}', but there is '{argument}'")
        } else {
            match ard::similar::closest(word, known) {
                Some(similar) => {
                    format!("unknown edit '{mark} {word}'; did you mean '{mark} {similar}'?")
                }
                None => format!("unknown edit '{mark} {word}'"),
            }
        };
        format!(
            "{similar}. If this line is content, choose another mark with --mark, such as --mark '%%'"
        )
    }

    fn close(&mut self) {
        let Some(open) = self.open.take() else {
            return;
        };
        self.count -= 1;
        if open.is_broken {
            self.count += 1;
            self.broken.push(self.count);
            self.number = None;
            return;
        }
        self.add(open.line, open.written);
    }
}

pub fn finish(written: &Written, mark: &str) -> Result<Op, String> {
    let keyword = written.keyword.as_str();
    if keyword == "patch" {
        return Ok(Op::Refused(written.argument.clone()));
    }
    let mut arguments = Arguments {
        keyword,
        rest: &written.argument,
    };
    let last = written.parts.last().expect("there is a first part");
    let last = last.0.as_str();
    let needed = match keyword {
        "replace" | "regex" | "block" | "lines" => "with",
        "before" | "after" => "insert",
        _ => "",
    };
    if last != needed {
        let missing = if keyword == "block" && last.is_empty() {
            "to"
        } else {
            needed
        };
        return Err(format!("'{mark} {keyword}' has no '{mark} {missing}'"));
    }
    let mut parts = written.parts.iter().map(|(_, body)| body.clone());
    let first = parts.next().expect("there is a first part");
    let mut next = || parts.next().expect("the parts were checked");
    let needs_text = |body: &Body, what: &str| {
        if body.iter().all(String::is_empty) {
            Err(format!("'{mark} {what}' has no text to look for"))
        } else {
            Ok(())
        }
    };
    let op = match keyword {
        "replace" | "regex" | "delete" | "before" | "after" => {
            needs_text(&first, keyword)?;
            let form = &written.form;
            let below = Some(&form.headers).filter(|headers| !headers.is_empty());
            let search = Search {
                count: arguments.count()?,
                scope: match below {
                    Some(headers) => Some(Scope::Below(headers.clone())),
                    None => arguments.scope()?,
                },
                text: first,
                is_whole: form.is_whole,
                is_last: form.is_last,
            };
            match keyword {
                "replace" => Op::Replace(search, next()),
                "regex" => Op::Regex(search, next()),
                "delete" => Op::Delete(search),
                "before" => Op::Before(search, next()),
                _ => Op::After(search, next()),
            }
        }
        "block" => {
            needs_text(&first, "block")?;
            let last = next();
            needs_text(&last, "to")?;
            Op::Block {
                scope: arguments.scope()?,
                first,
                last,
                new: next(),
            }
        }
        "lines" => {
            let (start, end) = arguments.lines(mark)?;
            if first.is_empty() {
                return Err(format!(
                    "'{mark} lines' needs the text of these lines before '{mark} with', to check it"
                ));
            }
            let mut rest: Vec<Body> = parts.collect();
            let new = rest.pop().expect("the parts were checked");
            Op::Lines {
                start,
                end,
                first,
                last: rest.pop(),
                new,
            }
        }
        "symbol" => {
            let name = std::mem::take(&mut arguments.rest).trim();
            if name.is_empty() || read_lines(name).is_some() {
                return Err(format!(
                    "'{mark} symbol' needs the name of a function or type, as in '{mark} symbol Reader::open'"
                ));
            }
            if first.iter().all(|line| line.trim().is_empty()) {
                return Err(format!(
                    "'{mark} symbol' has no new code below it; to delete code, use '{mark} delete' or '{mark} block'"
                ));
            }
            let Scope::Symbol(name, line) = read_scope(name)? else {
                unreachable!("lines were refused");
            };
            Op::Symbol {
                name,
                line,
                new: first,
            }
        }
        "move" => {
            if first.iter().any(|line| !line.trim().is_empty()) {
                return Err(format!(
                    "'{mark} move' takes no text below it; to change the code as well, add an edit of its own, such as '{mark} replace in NAME'"
                ));
            }
            read_move(std::mem::take(&mut arguments.rest), mark)?
        }
        "append" => Op::Append(first),
        "create" => Op::Create(first),
        "section" => {
            let scope = arguments.scope_before_title()?;
            let (level, title) = arguments.title(mark)?;
            Op::Section {
                scope,
                level,
                title,
                new: first,
            }
        }
        "json" => {
            let (action, path) = arguments.action(mark)?;
            check_action(action, &first, mark, keyword)?;
            Op::Json(action, path, first)
        }
        "xml" => {
            let (action, path) = arguments.action(mark)?;
            check_action(action, &first, mark, keyword)?;
            Op::Xml(action, path, first)
        }
        "xcstrings" => {
            let Some((language, key)) = arguments.rest.split_once(' ') else {
                return Err(format!(
                    "'{mark} xcstrings' needs a language and a key, as in '{mark} xcstrings ja Hello'"
                ));
            };
            if !is_language(language) {
                return Err(format!(
                    "'{language}' is no language code; write '{mark} xcstrings ja KEY', with the language before the key"
                ));
            }
            arguments.rest = "";
            Op::Xcstrings {
                language: language.to_owned(),
                key: key.to_owned(),
                value: first,
            }
        }
        _ => return Err(format!("unknown edit '{mark} {keyword}'")),
    };
    arguments.end()?;
    Ok(op)
}

fn is_language(code: &str) -> bool {
    let mut parts = code.split(['-', '_']);
    let first = parts.next().unwrap_or_default();
    matches!(first.len(), 2 | 3)
        && first.bytes().all(|byte| byte.is_ascii_alphabetic())
        && parts.all(|part| {
            matches!(part.len(), 1..=8) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

fn check_action(action: Action, body: &Body, mark: &str, keyword: &str) -> Result<(), String> {
    let name = action.name();
    let is_blank = body.iter().all(|line| line.trim().is_empty());
    match action {
        Action::Delete if !is_blank => Err(format!(
            "'{mark} {keyword} delete' takes no content; what follows would be ignored"
        )),
        Action::Set | Action::Add if is_blank => {
            Err(format!("'{mark} {keyword} {name}' has no value below it"))
        }
        _ => Ok(()),
    }
}

struct Arguments<'a> {
    keyword: &'a str,
    rest: &'a str,
}

impl<'a> Arguments<'a> {
    fn word(&mut self, passes: impl Fn(&str) -> bool) -> Option<&'a str> {
        let rest = self.rest.trim_start();
        let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
        passes(word.trim_end()).then(|| {
            self.rest = after;
            word.trim_end()
        })
    }

    fn count(&mut self) -> Result<Count, String> {
        if self.word(|word| word == "all").is_some() {
            return Ok(Count::All);
        }
        let is_number = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
        match self.word(is_number).map(str::parse) {
            None => Ok(Count::Exactly(1)),
            Some(Ok(count)) if count > 0 => Ok(Count::Exactly(count)),
            Some(_) => Err("the number of matches has to be 1 or more".to_owned()),
        }
    }

    fn scope(&mut self) -> Result<Option<Scope>, String> {
        if self.word(|word| word == "in").is_none() {
            return Ok(None);
        }
        let scope = std::mem::take(&mut self.rest).trim();
        if scope == "*" {
            return Ok(None);
        }
        if scope.is_empty() {
            return Err("'in' needs lines or a name, as in 'in 40-80' or 'in open'".to_owned());
        }
        read_scope(scope).map(Some)
    }

    fn scope_before_title(&mut self) -> Result<Option<Scope>, String> {
        if self.word(|word| word == "in").is_none() {
            return Ok(None);
        }
        let lines = self.word(|_| true).unwrap_or_default();
        match read_scope(lines)? {
            scope @ Scope::Lines(..) => Ok(Some(scope)),
            Scope::Symbol(..) | Scope::Below(..) => Err(format!(
                "'section in' needs the line of the heading, not '{lines}'"
            )),
        }
    }

    fn lines(&mut self, mark: &str) -> Result<(usize, usize), String> {
        let word = self.word(|_| true).unwrap_or_default();
        match read_lines(word) {
            Some(lines) => check_lines(lines, word),
            None => Err(format!(
                "'{mark} lines' needs line numbers, as in '{mark} lines 42-97'"
            )),
        }
    }

    fn title(&mut self, mark: &str) -> Result<(usize, String), String> {
        let title = std::mem::take(&mut self.rest).trim();
        let level = title.bytes().take_while(|byte| *byte == b'#').count();
        let text = &title[level..];
        if !(1..=6).contains(&level) || !text.starts_with(' ') {
            return Err(format!(
                "'{mark} section' needs the heading as it is in the file, as in '{mark} section ## Usage'"
            ));
        }
        Ok((level, text.trim().to_owned()))
    }

    fn action(&mut self, mark: &str) -> Result<(Action, String), String> {
        let keyword = self.keyword;
        let word = self.word(|_| true).unwrap_or_default();
        let action = match word {
            "set" => Action::Set,
            "text" => Action::Text,
            "add" => Action::Add,
            "delete" => Action::Delete,
            other => {
                return Err(format!(
                    "'{mark} {keyword}' needs set, text, add or delete and a path, not '{other}'"
                ));
            }
        };
        let path = std::mem::take(&mut self.rest).trim();
        if path.is_empty() {
            return Err(format!("'{mark} {keyword} {word}' needs a path"));
        }
        Ok((action, path.to_owned()))
    }

    fn end(self) -> Result<(), String> {
        let rest = self.rest.trim();
        if rest.is_empty() {
            return Ok(());
        }
        let hint = match self.keyword {
            "replace" | "regex" | "delete" | "before" | "after" => {
                "; it takes a number or 'all', then 'in' and lines or a name. The text goes on the next line"
            }
            "block" => "; it takes 'in' and lines or a name. The text goes on the next line",
            "append" | "create" | "symbol" => "; the text goes on the next line",
            _ => "",
        };
        Err(format!(
            "cannot read '{rest}' after '{}'{hint}",
            self.keyword
        ))
    }
}

fn read_lines(text: &str) -> Option<(usize, usize)> {
    let number = |text: &str| -> Option<usize> {
        let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| text.parse().unwrap_or(usize::MAX))
    };
    match text.split_once('-') {
        Some((start, end)) => Some((number(start)?, number(end)?)),
        None => number(text).map(|line| (line, line)),
    }
}

pub fn count_lines(argument: &str) -> Option<usize> {
    let (start, end) = read_lines(argument.trim())?;
    end.checked_sub(start)
}

fn check_lines((start, end): (usize, usize), text: &str) -> Result<(usize, usize), String> {
    if start == 0 || end < start {
        return Err(format!(
            "'{text}' is no range of lines: they count from 1, and the first comes first"
        ));
    }
    Ok((start, end))
}

fn read_move(text: &str, mark: &str) -> Result<Op, String> {
    let example = format!("as in '{mark} move NAME to PATH' or '{mark} move NAME after OTHER'");
    let mut parts: Vec<(&str, &str)> = Vec::new();
    let (mut start, mut keyword, mut at) = (0, "", 0);
    for word in text.split(' ') {
        let is_place = |word: &str| matches!(word, "before" | "after" | "into");
        let is_new = |known: &str| {
            let is_used = parts.iter().any(|(other, _)| *other == known) || keyword == known;
            !is_used
        };
        let has_place = is_place(keyword) || parts.iter().any(|(other, _)| is_place(other));
        if (word == "to" && is_new("to")) || (is_place(word) && !has_place) {
            parts.push((keyword, text[start..at].trim()));
            keyword = word;
            start = at + word.len();
        }
        at += word.len() + 1;
    }
    parts.push((keyword, text[start.min(text.len())..].trim()));
    let part = |name: &str| {
        let mut parts = parts.iter();
        parts
            .find(|(other, _)| *other == name)
            .map(|(_, part)| *part)
    };
    let what = part("").unwrap_or_default();
    if what.is_empty() {
        return Err(format!(
            "'{mark} move' needs the name of a function or type, {example}"
        ));
    }
    if parts.len() == 1 {
        return Err(format!("say where '{what}' goes, {example}"));
    }
    if let Some((keyword, _)) = parts.iter().find(|(_, part)| part.is_empty()) {
        let what = if *keyword == "to" {
            "the path of a file"
        } else {
            "a name"
        };
        return Err(format!("'{keyword}' needs {what} behind it, {example}"));
    }
    let named = |text: &str| match read_scope(text) {
        Ok(Scope::Symbol(name, line)) => Ok(Named { name, line }),
        _ => Err(format!(
            "'{text}' is no name; '{mark} move' goes by the names of functions and types, {example}"
        )),
    };
    let place = ["before", "after", "into"]
        .into_iter()
        .find_map(|name| Some((name, part(name)?)));
    Ok(Op::Move {
        what: named(what)?,
        to: part("to").map(str::to_owned),
        place: match place {
            None => Place::End,
            Some(("before", name)) => Place::Before(named(name)?),
            Some(("after", name)) => Place::After(named(name)?),
            Some((_, name)) => Place::Into(named(name)?),
        },
    })
}

fn read_scope(text: &str) -> Result<Scope, String> {
    if let Some(lines) = read_lines(text) {
        let (start, end) = check_lines(lines, text)?;
        return Ok(Scope::Lines(start, end));
    }
    if let Some((name, line)) = text.rsplit_once('@')
        && let Some((line, _)) = read_lines(line)
        && !name.is_empty()
    {
        return Ok(Scope::Symbol(name.to_owned(), Some(line)));
    }
    Ok(Scope::Symbol(text.to_owned(), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edits(input: &str, mark: &str) -> Vec<Edit> {
        let found = parse(input, mark);
        assert_eq!(found.problems, []);
        found.edits
    }

    fn ops(input: &str) -> Vec<Op> {
        let edits = edits(input, DEFAULT_MARK);
        edits.into_iter().map(|edit| edit.op).collect()
    }

    fn message(input: &str) -> String {
        let problems = parse(input, DEFAULT_MARK).problems;
        let lines: Vec<String> = problems.iter().map(Problem::to_string).collect();
        lines.join("\n")
    }

    fn body(lines: &[&str]) -> Body {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    fn search(count: Count, scope: Option<Scope>, text: &[&str]) -> Search {
        Search {
            count,
            scope,
            text: body(text),
            is_whole: false,
            is_last: false,
        }
    }

    #[test]
    fn content_is_taken_as_it_is() {
        let input = "@@ replace\n  a \\n $x\t\n@@count\n @@ with\n@@ with\n\n@@@ b\n";
        assert_eq!(
            ops(input),
            [Op::Replace(
                search(
                    Count::Exactly(1),
                    None,
                    &["  a \\n $x\t", "@@count", " @@ with"]
                ),
                body(&["", "@@@ b"])
            )]
        );
    }

    #[test]
    fn places_of_a_move() {
        let named = |name: &str, line| Named {
            name: name.to_owned(),
            line,
        };
        for (line, what, to, place) in [
            ("a to b.rs", named("a", None), Some("b.rs"), Place::End),
            (
                "A::b@12 to c d.rs after E::f",
                named("A::b", Some(12)),
                Some("c d.rs"),
                Place::After(named("E::f", None)),
            ),
            (
                "a before b@3",
                named("a", None),
                None,
                Place::Before(named("b", Some(3))),
            ),
            (
                "a  into B to c.rs",
                named("a", None),
                Some("c.rs"),
                Place::Into(named("B", None)),
            ),
            (
                "a to how to.py before b",
                named("a", None),
                Some("how to.py"),
                Place::Before(named("b", None)),
            ),
        ] {
            let to = to.map(str::to_owned);
            let expected = Op::Move { what, to, place };
            assert_eq!(ops(&format!("@@ move {line}\n\n")), [expected], "{line}");
        }
        for (input, part) in [
            ("@@ move\n", "needs the name of a function or type"),
            ("@@ move a\n", "say where 'a' goes"),
            ("@@ move a to\n", "'to' needs the path of a file"),
            ("@@ move a after\n", "'after' needs a name"),
            ("@@ move to b.rs\n", "needs the name of a function or type"),
            ("@@ move 4-9 to b.rs\n", "'4-9' is no name"),
            ("@@ move a to b.rs\nx\n", "takes no text below it"),
            ("@@ move a\n@@ to b.rs\n", "in the line of '@@ move'"),
        ] {
            assert!(message(input).contains(part), "{input}: {}", message(input));
        }
    }

    #[test]
    fn counts_and_scopes() {
        for (line, count, scope) in [
            ("delete", Count::Exactly(1), None),
            ("delete 5", Count::Exactly(5), None),
            ("delete all", Count::All, None),
            (
                "delete in 40-80",
                Count::Exactly(1),
                Some(Scope::Lines(40, 80)),
            ),
            ("delete in 7", Count::Exactly(1), Some(Scope::Lines(7, 7))),
            (
                "delete 2 in Reader::open",
                Count::Exactly(2),
                Some(Scope::Symbol("Reader::open".into(), None)),
            ),
            (
                "delete all in Display for A@12 ",
                Count::All,
                Some(Scope::Symbol("Display for A".into(), Some(12))),
            ),
        ] {
            let expected = Op::Delete(search(count, scope, &["x"]));
            assert_eq!(ops(&format!("@@ {line}\nx\n")), [expected], "{line}");
        }
    }

    #[test]
    fn arguments_that_are_free_text() {
        assert_eq!(
            ops(
                "@@ xcstrings ja %d in all \nx\n@@ section in 12 ## A # b\n@@ json delete /a b/c\n"
            ),
            [
                Op::Xcstrings {
                    language: "ja".into(),
                    key: "%d in all ".into(),
                    value: body(&["x"])
                },
                Op::Section {
                    scope: Some(Scope::Lines(12, 12)),
                    level: 2,
                    title: "A # b".into(),
                    new: body(&[])
                },
                Op::Json(Action::Delete, "/a b/c".into(), body(&[])),
            ]
        );
    }

    #[test]
    fn a_file_line_holds_for_the_edits_below_it() {
        let input =
            "@@ append\n1\n@@ file a b.rs\n@@ append\n2\n@@ append\n3\n@@ file *\n@@ append\n4\n";
        let targets: Vec<Target> = edits(input, "@@")
            .into_iter()
            .map(|edit| edit.target)
            .collect();
        let path = Target::Path("a b.rs".into());
        assert_eq!(targets, [Target::Only, path.clone(), path, Target::Every]);
    }

    #[test]
    fn every_mistake_is_listed() {
        let text = message(
            "text\n@@ replace\na\n@@ replace\n@@ with\nb\n@@ -1,3 +1,4 @@\n@@ delete 0\nx\n@@ append\ny\n@@ with\nz\n",
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5, "{text}");
        for (line, part) in lines.iter().zip([
            "input line 1: content before",
            "edit 1 (input line 2): '@@ replace' has no '@@ with'",
            "edit 2 (input line 7): unknown edit '@@ -1,3'",
            "edit 3 (input line 8): the number of matches",
            "edit 4 (input line 12): '@@ with' does not belong after '@@ append'",
        ]) {
            assert!(line.starts_with(part), "{line}\n{part}");
        }
    }

    #[test]
    fn mistakes_name_the_way_out() {
        for (input, part) in [
            ("", "no edits in the input"),
            ("@@ replcae\nx\n", "did you mean '@@ replace'?"),
            (
                "@@ replace foo\nx\n@@ with\ny\n",
                "The text goes on the next line",
            ),
            ("@@ replace\nx\n@@ with y\n", "nothing can follow '@@ with'"),
            ("@@ block\nx\n@@ with\ny\n", "expected '@@ to'"),
            ("@@ block\nx\n", "has no '@@ to'"),
            ("@@ lines 9-3\nx\n@@ with\n", "no range of lines"),
            ("@@ lines 3\n@@ with\n", "needs the text of these lines"),
            ("@@ section Usage\nx\n", "'@@ section ## Usage'"),
            ("@@ json put /a\n1\n", "needs set, text, add or delete"),
            ("@@ json set /a\n", "has no value"),
            ("@@ json delete /a\n1\n", "takes no content"),
            ("@@ file\n@@ append\nx\n", "needs a path"),
            ("@@\n", "without a keyword"),
            ("@@ replace\n\n@@ with\nx\n", "no text to look for"),
        ] {
            let text = message(input);
            assert!(text.contains(part), "{input:?}: {text}");
        }
    }

    #[test]
    fn another_mark_makes_the_default_one_content() {
        let edits = edits("%% append\n@@ replace\n%%x\n", "%%");
        assert_eq!(edits[0].op, Op::Append(body(&["@@ replace", "%%x"])));
        assert!(check_mark("a b").is_err() && check_mark("").is_err() && check_mark("%%").is_ok());
    }
}
