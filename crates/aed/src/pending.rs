use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use ard::session::Session;

use crate::batch::Batch;
use crate::guard;
use crate::kept::{self, Kind};
use crate::script::{self, Body, DEFAULT_MARK, Op, Written};

const RECENT: Duration = Duration::from_secs(30 * 60);
const MIN_TEXT: usize = 3;

pub fn latest(file: &Path) -> Option<String> {
    let session = Session::of_caller(None).ok()?.id;
    let real = guard::real(file)?;
    let recent = kept::all(Kind::Batch).into_iter();
    let mut recent = recent.take_while(|(_, age, _)| *age <= RECENT);
    recent.find_map(|(id, age, content)| {
        let batch = Batch::read(&content).ok()?;
        let is_own = batch.session.as_deref() == Some(&session);
        (is_own && is_missing(&batch, age, &real)).then_some(id)
    })
}

pub fn is_pending(id: &str, file: &Path) -> bool {
    let found = kept::find(Kind::Batch, id).ok().flatten();
    let missing = || {
        let (age, content) = found?;
        let batch = Batch::read(&content).ok()?;
        Some(is_missing(&batch, age, &guard::real(file)?))
    };
    missing().unwrap_or(false)
}

fn is_missing(batch: &Batch, age: Duration, file: &Path) -> bool {
    let Ok(content) = fs::read(file) else {
        return false;
    };
    let failed_at = SystemTime::now() - age;
    let modified = fs::metadata(file).and_then(|found| found.modified());
    let is_newer = modified.is_ok_and(|modified| modified > failed_at);
    if !batch.missing.is_empty() && !is_newer && batch.names_file(file) {
        return true;
    }
    let text = trimmed(&String::from_utf8_lossy(&content));
    batch
        .edits_of(file)
        .any(|edit| !is_there(edit, &text) && !(is_newer && may_be_there(edit, &text)))
}

fn new_text(edit: &Written) -> Option<String> {
    let op = script::finish(edit, DEFAULT_MARK).ok()?;
    let has_groups = |new: &Body| new.iter().any(|line| line.contains('$'));
    let new = match &op {
        Op::Regex(_, new) if !has_groups(new) => new,
        op => op.new_text()?,
    };
    Some(trimmed(&new.join("\n")))
}

fn is_there(edit: &Written, text: &str) -> bool {
    let Some(new) = new_text(edit).filter(|new| new.trim().len() >= MIN_TEXT) else {
        return false;
    };
    let old = edit.part("").filter(|_| edit.keyword == "replace");
    let old = old.map_or(String::new(), |old| trimmed(&old.join("\n")));
    let is_left = !old.is_empty() && has(text, &old) && !has(&new, &old);
    has(text, &new) && old != new && !is_left
}

fn may_be_there(edit: &Written, text: &str) -> bool {
    let old = edit.part("").map(|old| trimmed(&old.join("\n")));
    let old = old.filter(|_| edit.parts.len() > 1).unwrap_or_default();
    let new = new_text(edit).unwrap_or_default();
    let is_new = |line: &&str| {
        line.contains(char::is_alphanumeric) && !old.lines().any(|other| other == *line)
    };
    let mut lines = new.lines().filter(is_new).peekable();
    lines.peek().is_none() || lines.any(|line| has(text, line))
}

fn trimmed(text: &str) -> String {
    text.lines().map(str::trim).collect::<Vec<_>>().join("\n")
}

fn has(text: &str, wanted: &str) -> bool {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let goes_on = |a: Option<char>, b: Option<char>| is_word(a) && is_word(b);
    let wanted = wanted.trim_matches('\n');
    text.match_indices(wanted).any(|(at, _)| {
        let (before, rest) = (&text[..at], &text[at + wanted.len()..]);
        !goes_on(before.chars().next_back(), wanted.chars().next())
            && !goes_on(wanted.chars().next_back(), rest.chars().next())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::parse;

    const MINUTE: Duration = Duration::from_secs(60);

    fn missing(edits: &str, age: Duration, now: &str) -> bool {
        static NUMBER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("aed-pending-{}-{number}", std::process::id());
        let directory = std::env::temp_dir().join(name);
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join("a.py");
        fs::write(&file, now).unwrap();
        let input = parse(edits, "@@");
        let files = ["a.py", "b.py"].map(str::to_owned).to_vec();
        let mut batch = Batch::new(directory.clone(), files, &input.edits);
        batch.missing = input.broken.unwrap_or_default();
        let found = is_missing(&batch, age, &guard::real(&file).unwrap());
        fs::remove_dir_all(directory).unwrap();
        found
    }

    #[test]
    fn an_edit_is_missing_until_its_text_is_there() {
        const EDIT: &str = "@@ file a.py\n@@ replace\nx = 1\n@@ with\nx = 20\ny = 3\n";
        const SHORT: &str = "@@ file a.py\n@@ replace\na\n@@ with\nb\n";
        const LONGER: &str = "@@ file a.py\n@@ replace\nx = 1\n@@ with\nx = 1\ny = 3\n";
        const DELETED: &str = "@@ file a.py\n@@ delete\nx = 1\n";
        const OTHER: &str = "@@ file b.py\n@@ delete\nx = 1\n";
        const BROKEN: &str = "@@ file a.py\n@@ replace\nx = 1\n";
        let just_now = Duration::ZERO;
        for (edits, age, now, expected) in [
            (EDIT, just_now, "x  = 1\n", true),
            (EDIT, just_now, "x = 1\n", true),
            (
                EDIT,
                just_now,
                "def f():\r\n    x = 20\r\n    y = 3\r\n",
                false,
            ),
            (EDIT, just_now, "x = 20\ny = 3\nx = 1\n", true),
            (EDIT, MINUTE, "x = 1\nz = 5\n", true),
            (EDIT, MINUTE, "x = int(1)\ny = 3\n", false),
            (EDIT, MINUTE, "x = 200\nyy = 3\n", true),
            (LONGER, just_now, "x = 1\ny = 3\n", false),
            (LONGER, just_now, "x = 1\n", true),
            (SHORT, just_now, "b c\n", true),
            (SHORT, MINUTE, "b c\n", false),
            (DELETED, just_now, "x = 2\n", true),
            (DELETED, MINUTE, "x = 2\n", false),
            (OTHER, just_now, "x = 1\n", false),
            (BROKEN, just_now, "x = 1\n", true),
            (BROKEN, MINUTE, "x = 1\n", false),
        ] {
            assert_eq!(missing(edits, age, now), expected, "{edits} {now}");
        }
    }
}
