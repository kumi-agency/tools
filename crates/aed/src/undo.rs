use std::ops::Range;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::kept::{self, Kind};
use crate::lines;
use crate::problem::{Code, Problem};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    length: usize,
    hash: [u64; 2],
}

impl State {
    fn of(content: &[u8]) -> Self {
        let start = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
        let hash = content.iter().fold(start, |hash, byte| {
            (hash ^ u128::from(*byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b)
        });
        Self {
            length: content.len(),
            hash: [(hash >> 64) as u64, hash as u64],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Piece {
    new: Range<usize>,
    old: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub shown: String,
    pub real: PathBuf,
    before: Option<State>,
    after: Option<State>,
    pieces: Vec<Piece>,
    pub encoding: Option<String>,
    pub directories: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    version: u32,
    pub directory: PathBuf,
    #[serde(default)]
    pub root: Option<PathBuf>,
    pub files: Vec<FileRecord>,
    #[serde(default)]
    pub given: Vec<PathBuf>,
    #[serde(skip)]
    old: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Changed,
    Undone,
    Other,
}

impl Record {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            version: VERSION,
            directory,
            root: None,
            files: Vec::new(),
            given: Vec::new(),
            old: Vec::new(),
        }
    }

    pub fn add(
        &mut self,
        shown: &str,
        real: PathBuf,
        before: Option<&[u8]>,
        after: Option<&[u8]>,
        encoding: Option<String>,
    ) {
        let (old, new) = (before.unwrap_or_default(), after.unwrap_or_default());
        let mut pieces = Vec::new();
        for (old_range, new_range) in differences(old, new) {
            pieces.push(Piece {
                new: new_range,
                old: old_range.len(),
            });
            self.old.extend(&old[old_range]);
        }
        let parents = real.ancestors().skip(1);
        let missing = parents.take_while(|parent| before.is_none() && !parent.exists());
        let mut directories: Vec<PathBuf> = missing.map(PathBuf::from).collect();
        directories.reverse();
        self.files.push(FileRecord {
            shown: shown.to_owned(),
            real,
            before: before.map(State::of),
            after: after.map(State::of),
            pieces,
            encoding,
            directories,
        });
    }

    pub fn save(&self) -> std::io::Result<String> {
        let mut content = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        content.push(b'\n');
        content.extend(&self.old);
        kept::save(Kind::Undo, &content).map(|(id, _)| id)
    }

    pub fn load(id: &str) -> Result<Option<Self>, Problem> {
        let failed =
            |error: String| Problem::new(Code::Io, format!("the change cannot be read: {error}"));
        let content = kept::load(Kind::Undo, id).map_err(|error| failed(error.to_string()))?;
        content
            .map(|content| Self::read(&content).map_err(failed))
            .transpose()
    }

    fn read(content: &[u8]) -> Result<Self, String> {
        let end = content.iter().position(|byte| *byte == b'\n');
        let end = end.ok_or("it is not complete")?;
        let mut record: Self =
            serde_json::from_slice(&content[..end]).map_err(|error| error.to_string())?;
        if record.version != VERSION {
            return Err("another version of aed has made it".to_owned());
        }
        record.old = content[end + 1..].to_vec();
        Ok(record)
    }

    pub fn all() -> Vec<(String, std::time::Duration, Self)> {
        let found = kept::all(Kind::Undo).into_iter();
        found
            .filter_map(|(id, age, content)| Some((id, age, Self::read(&content).ok()?)))
            .collect()
    }

    pub fn standing(&self, file: usize, now: Option<&[u8]>) -> Standing {
        let file = &self.files[file];
        let now = now.map(State::of);
        if now == file.after {
            Standing::Changed
        } else if now == file.before {
            Standing::Undone
        } else {
            Standing::Other
        }
    }

    pub fn restore(&self, file: usize, now: &[u8]) -> Result<Option<Vec<u8>>, Problem> {
        let mut old_at: usize = self.files[..file]
            .iter()
            .flat_map(|file| &file.pieces)
            .map(|piece| piece.old)
            .sum();
        let file = &self.files[file];
        let Some(before) = file.before else {
            return Ok(None);
        };
        let damaged = || Problem::new(Code::Io, "what is kept of the old file is damaged");
        let mut out = Vec::with_capacity(before.length);
        let mut at = 0;
        for piece in &file.pieces {
            out.extend(now.get(at..piece.new.start).ok_or_else(damaged)?);
            let old = self.old.get(old_at..old_at + piece.old);
            out.extend(old.ok_or_else(damaged)?);
            old_at += piece.old;
            at = piece.new.end;
        }
        out.extend(now.get(at..).ok_or_else(damaged)?);
        if State::of(&out) != before {
            return Err(damaged());
        }
        Ok(Some(out))
    }
}

fn differences(old: &[u8], new: &[u8]) -> Vec<(Range<usize>, Range<usize>)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let rest = old[start..].iter().rev().zip(new[start..].iter().rev());
    let end = rest.take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    if old.is_empty() && new.is_empty() {
        return Vec::new();
    }
    fn texts<'a>(bytes: &'a [u8], lines: &[Range<usize>]) -> Vec<&'a [u8]> {
        lines.iter().map(|line| &bytes[line.clone()]).collect()
    }
    let split = |bytes: &[u8]| -> Vec<Range<usize>> {
        let mut at = 0;
        let lines = bytes.split_inclusive(|byte| *byte == b'\n');
        lines
            .map(|line| {
                at += line.len();
                at - line.len()..at
            })
            .collect()
    };
    let (old_lines, new_lines) = (split(old), split(new));
    let changed = lines::ranges(&texts(old, &old_lines), &texts(new, &new_lines));
    let place = |lines: &[Range<usize>], range: &Range<usize>, length: usize| {
        let at = |line: usize| lines.get(line).map_or(length, |line| line.start);
        start + at(range.start)..start + at(range.end)
    };
    changed
        .iter()
        .map(|(a, b)| {
            (
                place(&old_lines, a, old.len()),
                place(&new_lines, b, new.len()),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_content_comes_back() {
        let many = |changed: usize| -> String {
            (0..500)
                .map(|n| format!("line {n}{}\n", if n % 100 == changed { "!" } else { "" }))
                .collect()
        };
        let (first, second) = (many(3), many(7));
        type Content<'a> = Option<&'a [u8]>;
        let cases: [(Content, Content); 9] = [
            (Some(b"a\nb\nc\n"), Some(b"a\nB\nc\n")),
            (Some(b"a\nb"), Some(b"a\n")),
            (Some(b""), Some(b"a\n")),
            (Some(b"a\n"), Some(b"")),
            (Some(b"\xFF\r\n\0x"), Some(b"\xFF\n\0y")),
            (Some(b"aaaa"), Some(b"aa")),
            (None, Some(b"new\n")),
            (Some(b"gone\n"), None),
            (Some(first.as_bytes()), Some(second.as_bytes())),
        ];
        let mut record = Record::new(PathBuf::new());
        for (before, after) in cases {
            record.add("x", PathBuf::from("/x"), before, after, None);
        }
        assert!(record.old.len() < 300, "{}", record.old.len());
        let content = serde_json::to_vec(&record).unwrap();
        let content = [&content[..], b"\n", &record.old].concat();
        let record = Record::read(&content).unwrap();
        for (index, (before, after)) in cases.into_iter().enumerate() {
            assert_eq!(record.standing(index, after), Standing::Changed);
            assert_eq!(record.standing(index, before), Standing::Undone);
            assert_eq!(record.standing(index, Some(b"zz")), Standing::Other);
            let found = record.restore(index, after.unwrap_or_default()).unwrap();
            assert_eq!(found.as_deref(), before, "{index}");
        }
        assert!(record.restore(0, b"a\nX\nc\nd\n").is_err());
    }
}
