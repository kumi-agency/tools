use std::ops::Range;

const MAX_COMMENT_LINES: usize = 200;
const MAX_LISTED: usize = 160;

pub(crate) struct Source<'a> {
    pub text: &'a str,
    pub lines: Vec<usize>,
}

impl<'a> Source<'a> {
    pub fn new(text: &'a str) -> Self {
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        Self {
            text,
            lines: std::iter::once(0).chain(breaks).collect(),
        }
    }

    pub fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|start| *start <= at)
    }

    pub fn last_line(&self, range: &Range<usize>) -> usize {
        self.line_of(range.end.max(range.start + 1) - 1)
    }

    pub fn line(&self, line: usize) -> &'a str {
        let end = self.lines.get(line).copied().unwrap_or(self.text.len());
        self.text[self.lines[line - 1]..end].trim()
    }

    pub fn above(&self, at: usize, marks: &[&str]) -> usize {
        let own = self.line_of(at);
        let mut line = own;
        while line > 1 {
            let above = self.line(line - 1);
            if marks.iter().any(|mark| above.starts_with(mark)) {
                line -= 1;
            } else if above.ends_with("*/") && !above.contains("/*!") {
                let mut start = (1..line).rev().take(MAX_COMMENT_LINES);
                match start.find(|start| self.line(*start).starts_with("/*")) {
                    Some(start) => line = start,
                    None => return line,
                }
            } else {
                return line;
            }
        }
        line
    }
}

pub(crate) fn list(names: impl Iterator<Item = String>, total: usize) -> String {
    let mut line = String::new();
    for (index, name) in names.enumerate() {
        let between = if line.is_empty() { "" } else { ", " };
        if !line.is_empty() && line.chars().count() + name.chars().count() > MAX_LISTED {
            return format!("{line}, +{}", total - index);
        }
        line += between;
        line += &name;
    }
    line
}
