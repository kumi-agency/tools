use std::collections::HashSet;
use std::ops::Range;

use crate::language::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Word,
    Text,
    Mark(u8),
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub token: Token,
    pub range: Range<usize>,
    pub starts_line: bool,
}

impl Piece {
    pub fn is(&self, mark: u8) -> bool {
        self.token == Token::Mark(mark)
    }
}

struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    language: Language,
    unclosed: HashSet<&'a str>,
    errors: Vec<usize>,
}

pub fn pieces(text: &str, language: Language) -> (Vec<Piece>, Vec<usize>) {
    let mut lexer = Lexer {
        text,
        bytes: text.as_bytes(),
        language,
        unclosed: HashSet::new(),
        errors: Vec::new(),
    };
    let mut pieces = Vec::new();
    let mut at = if text.starts_with('\u{FEFF}') { 3 } else { 0 };
    let mut starts_line = true;
    while at < text.len() {
        let byte = lexer.bytes[at];
        if byte == b'\n' {
            starts_line = true;
            at += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if let Some(end) = lexer.comment_end(at) {
            at = end;
            continue;
        }
        let (token, end) = lexer.token(at);
        pieces.push(Piece {
            token,
            range: at..end,
            starts_line,
        });
        starts_line = false;
        at = end;
    }
    (pieces, lexer.errors)
}

impl<'a> Lexer<'a> {
    fn is(&self, at: usize, wanted: &[u8]) -> bool {
        self.bytes[at..].starts_with(wanted)
    }

    fn find(&self, from: usize, wanted: &str) -> Option<usize> {
        let found = self.bytes[from..]
            .windows(wanted.len())
            .position(|part| part == wanted.as_bytes());
        found.map(|length| from + length)
    }

    fn line_end(&self, at: usize) -> usize {
        let length = self.bytes[at..].iter().position(|byte| *byte == b'\n');
        length.map_or(self.bytes.len(), |length| at + length)
    }

    fn comment_end(&mut self, at: usize) -> Option<usize> {
        let has_hash = self.language != Language::Proto;
        let has_slashes = self.language != Language::GraphQl;
        if (has_hash && self.is(at, b"#")) || (has_slashes && self.is(at, b"//")) {
            return Some(self.line_end(at));
        }
        if !has_slashes || !self.is(at, b"/*") {
            return None;
        }
        let end = match self.unclosed.contains("/*") {
            true => None,
            false => self.find(at + 2, "*/"),
        };
        Some(match end {
            Some(end) => end + 2,
            None => self.give_up(at, "/*"),
        })
    }

    fn give_up(&mut self, start: usize, mark: &'a str) -> usize {
        self.unclosed.insert(mark);
        self.errors.push(start);
        self.line_end(start)
    }

    fn is_word(&self, byte: u8) -> bool {
        byte.is_ascii_alphanumeric()
            || byte == b'_'
            || byte >= 0x80
            || match self.language {
                Language::Proto => byte == b'.',
                Language::Terraform => byte == b'-',
                _ => false,
            }
    }

    fn token(&mut self, at: usize) -> (Token, usize) {
        let byte = self.bytes[at];
        let is_text = match self.language {
            Language::Proto => matches!(byte, b'"' | b'\''),
            _ => byte == b'"',
        };
        if is_text {
            return (Token::Text, self.text_end(at));
        }
        if self.language == Language::Terraform
            && let Some(end) = self.heredoc_end(at)
        {
            return (Token::Text, end);
        }
        let rest = self.bytes[at..].iter();
        match rest.take_while(|byte| self.is_word(**byte)).count() {
            0 => (Token::Mark(byte), at + 1),
            length => (Token::Word, at + length),
        }
    }

    fn text_end(&mut self, start: usize) -> usize {
        if self.language == Language::GraphQl && self.is(start, b"\"\"\"") {
            let mut at = start + 3;
            while let Some(end) = self.find(at, "\"\"\"") {
                if self.bytes[end - 1] != b'\\' {
                    return end + 3;
                }
                at = end + 3;
            }
            return self.give_up(start, "\"\"\"");
        }
        let quote = self.bytes[start];
        let is_lost = self.unclosed.contains("${");
        let has_templates = self.language == Language::Terraform && !is_lost;
        let mut around = vec![quote];
        let mut at = start + 1;
        while let Some(&byte) = self.bytes.get(at) {
            let is_inside = around.last() == Some(&quote);
            let is_template = matches!(byte, b'$' | b'%') && self.is(at + 1, b"{");
            at += 1;
            if !is_inside {
                match byte {
                    b'{' => around.push(byte),
                    b'"' => around.push(quote),
                    b'}' => {
                        around.pop();
                    }
                    _ => {}
                }
            } else if byte == quote {
                around.pop();
                if around.is_empty() {
                    return at;
                }
            } else if byte == b'\\' {
                at += 1;
            } else if has_templates && is_template {
                at += 1;
                if self.bytes[at - 3] != byte {
                    around.push(b'{');
                }
            } else if byte == b'\n' && around.len() == 1 {
                break;
            }
        }
        if around.len() > 1 {
            return self.give_up(start, "${");
        }
        self.errors.push(start);
        self.line_end(start)
    }

    fn heredoc_end(&mut self, start: usize) -> Option<usize> {
        let rest = self.text[start..].strip_prefix("<<")?;
        let rest = rest.strip_prefix('-').unwrap_or(rest);
        let end = self.line_end(start);
        let tag = rest[..end - (self.text.len() - rest.len())].trim();
        if tag.is_empty() || !tag.bytes().all(|byte| self.is_word(byte)) {
            return None;
        }
        let mut at = end + 1;
        while at < self.text.len() && !self.unclosed.contains(tag) {
            let end = self.line_end(at);
            if self.text[at..end].trim() == tag {
                return Some(end);
            }
            at = end + 1;
        }
        Some(self.give_up(start, tag))
    }
}
