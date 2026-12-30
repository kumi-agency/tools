use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Word,
    Quoted,
    Text,
    Template,
    Mark(u8),
    Delimiter,
    Separator,
}

#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    pub text: &'a str,
    bytes: &'a [u8],
    pub at: usize,
    pub delimiter: Option<&'a str>,
    body: Option<&'a str>,
    has_escapes: bool,
    is_conditional: bool,
    pub errors: Vec<usize>,
}

pub fn line_end(bytes: &[u8], at: usize) -> usize {
    let rest = bytes[at..].iter();
    rest.take_while(|byte| **byte != b'\n').count() + at
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'@' | b'#') || byte >= 0x80
}

fn find(bytes: &[u8], from: usize, wanted: &[u8]) -> Option<usize> {
    let rest = bytes.get(from..)?;
    let found = rest.windows(wanted.len()).position(|part| part == wanted);
    found.map(|at| from + at)
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Self {
        const SAMPLE: usize = 256 * 1024;
        let bytes = text.as_bytes();
        let start = &bytes[..bytes.len().min(SAMPLE)];
        let is_mysql = start.contains(&b'`') || find(start, 0, b"ENGINE=").is_some();
        Self {
            text,
            bytes,
            at: if text.starts_with('\u{FEFF}') { 3 } else { 0 },
            delimiter: None,
            body: None,
            has_escapes: is_mysql,
            is_conditional: false,
            errors: Vec::new(),
        }
    }

    fn byte(&self, at: usize) -> u8 {
        self.bytes.get(at).copied().unwrap_or_default()
    }

    pub fn is(&self, range: &Range<usize>, word: &str) -> bool {
        self.text[range.clone()].eq_ignore_ascii_case(word)
    }

    pub fn is_any(&self, range: &Range<usize>, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(range, word))
    }

    pub fn starts_line(&self, at: usize) -> bool {
        let before = self.bytes[..at].iter().rev();
        let mut before = before.skip_while(|byte| matches!(byte, b' ' | b'\t'));
        before.next().is_none_or(|byte| *byte == b'\n')
    }

    fn is_alone(&self, range: &Range<usize>) -> bool {
        let rest = &self.text[range.end..line_end(self.bytes, range.end)];
        self.starts_line(range.start) && rest.trim().chars().all(|c| c.is_ascii_digit())
    }

    pub fn skip_line(&mut self) -> &'a str {
        let end = line_end(self.bytes, self.at);
        let line = &self.text[self.at..end];
        self.at = end;
        line
    }

    fn skip_space(&mut self) {
        loop {
            let (byte, next) = (self.byte(self.at), self.byte(self.at + 1));
            match (byte, next) {
                (b' ' | b'\t' | b'\r' | b'\n' | 0x0C, _) => self.at += 1,
                (b'-', b'-') => self.at = line_end(self.bytes, self.at),
                (b'#', next) if !is_word(next) && !matches!(next, b'>' | b'-' | b'=') => {
                    self.at = line_end(self.bytes, self.at);
                }
                (b'#', _) if self.has_escapes && self.starts_line(self.at) => {
                    self.at = line_end(self.bytes, self.at);
                }
                (b'/', b'*') if self.byte(self.at + 2) == b'!' => {
                    self.is_conditional = true;
                    self.at += 3;
                    while self.byte(self.at).is_ascii_digit() {
                        self.at += 1;
                    }
                }
                (b'*', b'/') if self.is_conditional => {
                    self.is_conditional = false;
                    self.at += 2;
                }
                (b'/', b'*') => self.at = self.comment_end(self.at),
                (b'{', b'#') => match find(self.bytes, self.at, b"#}") {
                    Some(end) => self.at = end + 2,
                    None => return,
                },
                _ => return,
            }
            if self.at >= self.bytes.len() {
                return;
            }
        }
    }

    fn comment_end(&mut self, start: usize) -> usize {
        let mut depth = 0;
        let mut at = start;
        while at < self.bytes.len() {
            match (self.byte(at), self.byte(at + 1)) {
                (b'/', b'*') => {
                    depth += 1;
                    at += 2;
                }
                (b'*', b'/') => {
                    depth -= 1;
                    at += 2;
                    if depth == 0 {
                        return at;
                    }
                }
                _ => at += 1,
            }
        }
        if let Some(end) = find(self.bytes, start + 2, b"*/") {
            return end + 2;
        }
        self.errors.push(start);
        line_end(self.bytes, start)
    }

    fn string_end(&mut self, start: usize, quote: u8, has_escapes: bool) -> usize {
        let mut at = start + 1;
        while at < self.bytes.len() {
            let byte = self.bytes[at];
            if byte == b'\\' && quote != b'`' {
                let next = self.byte(at + 1);
                let after = self.byte(at + 2);
                let is_escape = has_escapes || (next == quote && after.is_ascii_alphanumeric());
                at += if is_escape { 2 } else { 1 };
            } else if byte == quote {
                if self.byte(at + 1) != quote {
                    return at + 1;
                }
                at += 2;
            } else {
                at += 1;
            }
        }
        self.errors.push(start);
        line_end(self.bytes, start)
    }

    fn dollar_end(&self, start: usize) -> Option<usize> {
        let rest = self.bytes[start + 1..].iter();
        let tag = rest.take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_');
        let end = start + 1 + tag.count();
        if self.byte(end) != b'$' || self.byte(start + 1).is_ascii_digit() {
            return None;
        }
        let tag = &self.bytes[start..=end];
        find(self.bytes, end + 1, tag).map(|at| at + tag.len())
    }

    pub fn enter_body(&mut self, range: &Range<usize>) {
        let text = &self.text[range.clone()];
        let tag = text.strip_prefix('$').and_then(|rest| rest.find('$'));
        if let Some(length) = tag {
            self.body = Some(&text[..length + 2]);
            self.at = range.start + length + 2;
        }
    }

    fn bracket_end(&self, start: usize) -> Option<usize> {
        let before = self.bytes[..start].last().copied().unwrap_or_default();
        if is_word(before) || matches!(before, b']' | b')') {
            return None;
        }
        let rest = &self.bytes[start + 1..];
        let length = rest
            .iter()
            .position(|byte| matches!(byte, b']' | b'\n' | b'\'' | b'"' | b'['))?;
        (length > 0 && rest[length] == b']').then_some(start + length + 2)
    }

    fn template_end(&self, start: usize) -> Option<usize> {
        let close: &[u8] = match self.byte(start + 1) {
            b'{' => b"}}",
            b'%' => b"%}",
            _ => return None,
        };
        find(self.bytes, start, close).map(|end| end + 2)
    }

    pub fn peek(&self) -> Option<(Token, Range<usize>)> {
        let mut ahead = Self {
            errors: Vec::new(),
            ..*self
        };
        ahead.next()
    }
}

impl Iterator for Lexer<'_> {
    type Item = (Token, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        self.skip_space();
        let start = self.at;
        let byte = *self.bytes.get(start)?;
        if let Some(delimiter) = self.delimiter
            && self.bytes[start..].starts_with(delimiter.as_bytes())
        {
            self.at += delimiter.len();
            return Some((Token::Delimiter, start..self.at));
        }
        if let Some(tag) = self.body
            && self.bytes[start..].starts_with(tag.as_bytes())
        {
            self.body = None;
            self.at += tag.len();
            return Some((Token::Mark(byte), start..self.at));
        }
        let (token, end) = match byte {
            b'\'' => {
                let before = self.bytes[..start].last().copied().unwrap_or_default();
                let has_escapes = self.has_escapes || matches!(before, b'e' | b'E');
                (Token::Text, self.string_end(start, byte, has_escapes))
            }
            b'"' | b'`' => {
                let end = self.string_end(start, byte, self.has_escapes);
                (Token::Quoted, end)
            }
            b'[' => match self.bracket_end(start) {
                Some(end) => (Token::Quoted, end),
                None => (Token::Mark(byte), start + 1),
            },
            b'{' => match self.template_end(start) {
                Some(end) => (Token::Template, end),
                None => (Token::Mark(byte), start + 1),
            },
            b'$' if self.dollar_end(start).is_some() => {
                (Token::Text, self.dollar_end(start).unwrap_or(start + 1))
            }
            b';' if self.delimiter.is_none() => (Token::Delimiter, start + 1),
            byte if is_word(byte) => {
                let rest = self.bytes[start..].iter();
                let end = start + rest.take_while(|byte| is_word(**byte)).count();
                let range = start..end;
                if self.is(&range, "GO") && self.is_alone(&range) {
                    self.at = line_end(self.bytes, end);
                    return Some((Token::Separator, range));
                }
                (Token::Word, end)
            }
            b'/' if self.is_alone(&(start..start + 1)) => (Token::Separator, start + 1),
            _ => (Token::Mark(byte), start + 1),
        };
        self.at = end;
        Some((token, start..end))
    }
}
