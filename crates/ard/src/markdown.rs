use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::language::Language;
use crate::syntax::{Kind, Symbol};

const MAX_SCOPE: usize = 1000;
const UNTITLED: &str = "(untitled)";

struct Heading {
    level: usize,
    title: String,
    range: Range<usize>,
}

pub fn sections(text: &str, language: Language) -> Vec<Symbol> {
    let headings = match language {
        Language::Mdx => headings(&without_tags(text)),
        _ => headings(text),
    };
    let lines: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |at: usize| lines.partition_point(|start| *start <= at);
    let has_title = headings.split_first().is_some_and(|(first, others)| {
        !others.is_empty() && others.iter().all(|other| other.level > first.level)
    });

    let mut sections: Vec<Symbol> = Vec::with_capacity(headings.len());
    let mut open: Vec<(usize, usize)> = Vec::new();
    let close = |sections: &mut Vec<Symbol>, index: usize, at: usize| {
        let section: &mut Symbol = &mut sections[index];
        let start = section.signature_range.start;
        section.end = line_of(start + text[start..at].trim_end().len().max(1) - 1);
    };
    for heading in headings {
        while let Some((_, index)) = open.pop_if(|(level, _)| *level >= heading.level) {
            close(&mut sections, index, heading.range.start);
        }
        let scope = open.last().map(|(_, index)| *index);
        let scope = scope.filter(|index| !(has_title && *index == 0));
        let scope = scope.map_or("", |index| sections[index].name.as_str());
        let name = if scope.is_empty() || scope.len() > MAX_SCOPE {
            heading.title.clone()
        } else {
            format!("{scope}::{}", heading.title)
        };
        let start = line_of(heading.range.start);
        let marks = "#".repeat(heading.level);
        sections.push(Symbol {
            kind: Kind::Section,
            name,
            start,
            end: start,
            depth: open.len(),
            signature: format!("{marks} {}", heading.title),
            signature_range: heading.range,
            is_declaration: false,
        });
        open.push((heading.level, sections.len() - 1));
    }
    for (_, index) in open {
        close(&mut sections, index, text.len());
    }
    sections
}

fn without_tags(text: &str) -> Cow<'_, str> {
    let is_tag = |line: &str| {
        let line = line.trim();
        line.len() > 2 && line.starts_with('<') && line.ends_with('>') && !line.starts_with("<!")
    };
    if !text.lines().any(is_tag) {
        return Cow::Borrowed(text);
    }
    let blank = |line: &str| match line.strip_suffix('\n') {
        Some(line) => " ".repeat(line.len()) + "\n",
        None => " ".repeat(line.len()),
    };
    let lines = text.split_inclusive('\n');
    let lines = lines.map(|line| match is_tag(line) {
        true => Cow::Owned(blank(line)),
        false => Cow::Borrowed(line),
    });
    Cow::Owned(lines.collect())
}

fn headings(text: &str) -> Vec<Heading> {
    let skipped = front_matter(text);
    let mut headings = Vec::new();
    let mut depth = 0;
    let mut current: Option<Heading> = None;
    for (event, range) in Parser::new_ext(&text[skipped..], options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) if depth == 0 => {
                current = Some(Heading {
                    level: level as usize,
                    title: String::new(),
                    range: range.start + skipped..range.end + skipped,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(mut heading) = current.take() {
                    heading.title = tidy(&heading.title);
                    if heading.title.is_empty() {
                        heading.title = UNTITLED.to_owned();
                    }
                    headings.push(heading);
                }
            }
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::FootnoteDefinition(_)) => {
                depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::FootnoteDefinition) => {
                depth -= 1;
            }
            event => {
                if let Some(heading) = &mut current {
                    push_text(&mut heading.title, &event);
                }
            }
        }
    }
    headings
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_HEADING_ATTRIBUTES
}

fn push_text(out: &mut String, event: &Event) {
    match event {
        Event::Text(text) | Event::Code(text) => *out += text,
        Event::SoftBreak | Event::HardBreak => out.push(' '),
        Event::InlineHtml(tag) if tag.starts_with("<br") => out.push(' '),
        Event::FootnoteReference(name) => *out += &format!("[^{name}]"),
        _ => {}
    }
}

fn tidy(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    match title.rsplit_once("{/*") {
        Some((before, comment)) if comment.ends_with("*/}") => before.trim_end().to_owned(),
        _ => title,
    }
}

pub(crate) fn title_of(heading: &str) -> String {
    let marks = heading.len() - heading.trim_start_matches('#').len();
    let is_marked = (1..=6).contains(&marks) && heading[marks..].starts_with(' ');
    let text = if is_marked {
        &heading[marks..]
    } else {
        heading
    };
    let line = format!(
        "# {}",
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    let mut title = String::new();
    for event in Parser::new_ext(&line, options()) {
        push_text(&mut title, &event);
    }
    tidy(&title)
}

fn front_matter(text: &str) -> usize {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next().unwrap_or_default();
    let fence = first.trim_end();
    if !matches!(fence, "---" | "+++") {
        return 0;
    }
    let mut length = first.len();
    let mut has_key = false;
    let mut is_empty = true;
    for line in lines {
        length += line.len();
        let content = line.trim_end();
        if content == fence || (fence == "---" && content == "...") {
            return if has_key || is_empty { length } else { 0 };
        }
        if content.is_empty() {
            continue;
        }
        is_empty = false;
        if fence == "+++" {
            has_key |= content.contains('=');
            continue;
        }
        let is_key = content.contains(": ") || content.ends_with(':');
        has_key |= is_key;
        if !is_key && !content.starts_with([' ', '\t', '#', '-', ']', '}']) {
            return 0;
        }
    }
    0
}
