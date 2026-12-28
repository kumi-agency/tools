use hayro_interpret::kurbo::Vec2;

pub(super) const UNKNOWN: char = '\u{FFFD}';

const APART: f64 = 0.9;
const SPACE: f64 = 0.17;
const WIDE_SPACE: f64 = 0.6;
const OVERLAP: f64 = 0.5;
const PARAGRAPH: f64 = 1.9;

const COLUMN_CHARS: usize = 20;
const MAX_DEPTH: usize = 6;

#[derive(Debug)]
pub(super) struct Glyph {
    pub text: String,
    pub start: Vec2,
    pub end: Vec2,
    pub direction: Vec2,
    pub size: f64,
}

#[derive(Debug, Clone)]
struct Piece {
    text: String,
    left: f64,
    right: f64,
    last: f64,
    base: f64,
    size: f64,
    order: usize,
}

type Row = Vec<Piece>;

struct Group {
    direction: Vec2,
    pieces: Vec<Piece>,
    glyphs: usize,
}

pub(super) fn text(glyphs: Vec<Glyph>) -> String {
    let mut groups: Vec<Group> = Vec::new();
    let mut last = None;
    let mut is_after_space = false;
    for glyph in glyphs {
        let text = clean(&glyph.text);
        if text.trim().is_empty() {
            is_after_space = true;
            continue;
        }
        let is_same = |group: &Group| group.direction.dot(glyph.direction) > 0.996;
        let known = last.filter(|index: &usize| is_same(&groups[*index]));
        let index = known.or_else(|| groups.iter().position(is_same));
        let index = index.unwrap_or_else(|| {
            groups.push(Group {
                direction: glyph.direction,
                pieces: Vec::new(),
                glyphs: 0,
            });
            groups.len() - 1
        });
        let is_next = last == Some(index);
        let group = &mut groups[index];
        let along = group.direction;
        let across = Vec2::new(-along.y, along.x);
        let left = glyph.start.dot(along);
        let piece = Piece {
            text,
            left,
            right: glyph.end.dot(along).max(left),
            last: left,
            base: glyph.start.dot(across),
            size: glyph.size,
            order: group.glyphs,
        };
        group.glyphs += 1;
        match group.pieces.last_mut() {
            Some(before) if is_next && before.is_followed_by(&piece) => {
                before.join(&piece, is_after_space);
            }
            _ => group.pieces.push(piece),
        }
        last = Some(index);
        is_after_space = false;
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.glyphs));
    let pages: Vec<String> = groups.into_iter().map(|group| page(group.pieces)).collect();
    let text = pages.join("\n");
    text.trim_end().to_owned()
}

fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{FB00}' => out += "ff",
            '\u{FB01}' => out += "fi",
            '\u{FB02}' => out += "fl",
            '\u{FB03}' => out += "ffi",
            '\u{FB04}' => out += "ffl",
            '\u{FB05}' | '\u{FB06}' => out += "st",
            '\u{AD}' => out.push('-'),
            '\u{F0B7}' | '\u{F0A7}' => out.push('•'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    if out.chars().nth(1).is_some() && out.chars().any(is_right_to_left) {
        out = out.chars().rev().collect();
    }
    out
}

fn is_wide(c: char) -> bool {
    matches!(u32::from(c),
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

fn is_right_to_left(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC)
}

impl Piece {
    fn is_followed_by(&self, next: &Self) -> bool {
        let size = self.size.max(next.size);
        let gap = next.left - self.right;
        (next.base - self.base).abs() < 0.4 * size
            && gap < APART * size
            && (gap > -OVERLAP * size && next.left > self.last - 0.1 * size)
    }

    fn join(&mut self, next: &Self, has_space: bool) {
        let gap = next.left - self.right;
        let larger = self.size.max(next.size);
        let size = self.size.min(next.size).max(0.5 * larger);
        let is_wide = self.text.chars().next_back().is_some_and(is_wide)
            && next.text.chars().next().is_some_and(is_wide);
        let limit = if is_wide { WIDE_SPACE } else { SPACE };
        if gap > limit * size || (has_space && gap > 0.06 * size) {
            self.text.push(' ');
        }
        if !(next.text.starts_with(UNKNOWN) && self.text.ends_with(UNKNOWN)) {
            self.text += &next.text;
        }
        self.left = self.left.min(next.left);
        self.right = self.right.max(next.right);
        self.last = next.last;
        if next.size > self.size {
            self.size = next.size;
            self.base = next.base;
        }
    }

    fn width(&self) -> usize {
        let width = |c| if is_wide(c) { 2 } else { 1 };
        self.text.chars().map(width).sum()
    }
}

fn page(pieces: Vec<Piece>) -> String {
    let mut sizes: Vec<f64> = pieces.iter().map(|piece| piece.size).collect();
    sizes.sort_by(f64::total_cmp);
    let size = sizes[sizes.len() / 2];
    let letters = pieces.iter().flat_map(|piece| piece.text.chars());
    let (mut backwards, mut others) = (0_usize, 0_usize);
    for c in letters.filter(|c| c.is_alphabetic()) {
        *(if is_right_to_left(c) {
            &mut backwards
        } else {
            &mut others
        }) += 1;
    }
    let mut blocks = Vec::new();
    let is_backwards = backwards > others;
    split_columns(rows(pieces), size, is_backwards, 0, &mut blocks);
    let mut out = String::new();
    for block in &blocks {
        if !out.is_empty() {
            out.push('\n');
        }
        let mut before: Option<&Piece> = None;
        for row in block {
            let first = &row[0];
            if let Some(before) = before
                && first.base - before.base > PARAGRAPH * first.size.max(before.size)
            {
                out.push('\n');
            }
            before = Some(first);
            let mut cells: Vec<String> = row.iter().map(|piece| in_order(&piece.text)).collect();
            if is_backwards {
                cells.reverse();
            }
            out += &cells.join("  ");
            out.push('\n');
        }
    }
    out
}

fn in_order(text: &str) -> String {
    if !text.chars().any(is_right_to_left) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().rev().collect();
    let is_forward = |c: char| c.is_alphanumeric() && !is_right_to_left(c);
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if !is_forward(chars[index]) {
            out.push(mirrored(chars[index]));
            index += 1;
            continue;
        }
        let run = chars[index..].iter();
        let run = run.take_while(|c| !is_right_to_left(**c)).count();
        let end = chars[index..index + run]
            .iter()
            .rposition(|c| is_forward(*c));
        let end = index + end.unwrap_or(0) + 1;
        out.extend(chars[index..end].iter().rev());
        index = end;
    }
    out
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

fn rows(mut pieces: Vec<Piece>) -> Vec<Row> {
    pieces.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut rows: Vec<Row> = Vec::new();
    for piece in pieces {
        let row = rows.last_mut().filter(|row| {
            let before = &row[row.len() - 1];
            let (small, large) = (before.size.min(piece.size), before.size.max(piece.size));
            piece.base - before.base < 0.35 * small.max(0.6 * large)
        });
        match row {
            Some(row) => row.push(piece),
            None => rows.push(vec![piece]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        let mut joined: Row = Vec::new();
        for piece in row.drain(..) {
            match joined.last_mut() {
                Some(before) if before.is_followed_by(&piece) => {
                    before.join(&piece, true);
                    before.order = before.order.min(piece.order);
                }
                _ => joined.push(piece),
            }
        }
        *row = joined;
    }
    rows
}

#[derive(Debug, Clone, Copy)]
struct Gap {
    left: f64,
    right: f64,
}

impl Gap {
    fn width(self) -> f64 {
        self.right - self.left
    }

    fn is_after(self, piece: &Piece) -> bool {
        piece.right <= self.left + 0.01
    }

    fn is_before(self, piece: &Piece) -> bool {
        piece.left >= self.right - 0.01
    }
}

fn gaps(row: &Row, left: f64, right: f64) -> Vec<Gap> {
    let mut gaps = Vec::new();
    let mut end = left;
    for piece in row {
        if piece.left > end {
            gaps.push(Gap {
                left: end,
                right: piece.left,
            });
        }
        end = end.max(piece.right);
    }
    if right > end {
        gaps.push(Gap { left: end, right });
    }
    gaps
}

fn common(a: &[Gap], b: &[Gap], min_width: f64) -> Vec<Gap> {
    let pairs = a.iter().flat_map(|a| b.iter().map(move |b| (a, b)));
    let shared = pairs.map(|(a, b)| Gap {
        left: a.left.max(b.left),
        right: a.right.min(b.right),
    });
    shared.filter(|gap| gap.width() >= min_width).collect()
}

fn split_columns(
    mut rows: Vec<Row>,
    size: f64,
    is_backwards: bool,
    depth: usize,
    blocks: &mut Vec<Vec<Row>>,
) {
    let pieces = || rows.iter().flatten();
    let left = pieces().map(|piece| piece.left).fold(f64::MAX, f64::min);
    let right = pieces().map(|piece| piece.right).fold(f64::MIN, f64::max);
    let mut plain: Vec<Row> = Vec::new();
    let mut start = 0;
    while depth < MAX_DEPTH && start + 3 <= rows.len() {
        let Some((end, gap)) = find_columns(&rows[start..], left, right, APART * size) else {
            plain.push(std::mem::take(&mut rows[start]));
            start += 1;
            continue;
        };
        if !plain.is_empty() {
            blocks.push(std::mem::take(&mut plain));
        }
        let mut sides = [Vec::new(), Vec::new()];
        for row in &mut rows[start..start + end] {
            let (before, after): (Row, Row) = row.drain(..).partition(|piece| gap.is_after(piece));
            for (side, row) in sides.iter_mut().zip([before, after]) {
                if !row.is_empty() {
                    side.push(row);
                }
            }
        }
        if is_backwards {
            sides.reverse();
        }
        for side in sides {
            split_columns(side, size, is_backwards, depth + 1, blocks);
        }
        start += end;
    }
    plain.extend(rows.into_iter().skip(start));
    if !plain.is_empty() {
        blocks.push(plain);
    }
}

fn find_columns(rows: &[Row], left: f64, right: f64, min_width: f64) -> Option<(usize, Gap)> {
    let mut shared = gaps(&rows[0], left, right);
    let mut found: Vec<Vec<Gap>> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            shared = common(&shared, &gaps(row, left, right), min_width);
        }
        let inside = shared.iter().copied();
        let inside: Vec<Gap> = inside
            .filter(|gap| gap.left > left && gap.right < right)
            .collect();
        if inside.is_empty() && index >= 2 {
            break;
        }
        found.push(inside);
    }
    let end = found.len();
    let rows = &rows[..end];
    if end < 3 {
        return None;
    }
    let count = |is_there: &dyn Fn(&Piece) -> bool| {
        let has = rows.iter().filter(|row| row.iter().any(is_there));
        has.count()
    };
    let has_both_sides = |gap: &&Gap| {
        count(&|piece| gap.is_after(piece)) >= 2 && count(&|piece| gap.is_before(piece)) >= 2
    };
    let widest = found[end - 1].iter().filter(has_both_sides);
    let gap = *widest.max_by(|a, b| a.width().total_cmp(&b.width()))?;
    are_columns(rows, gap).then_some((end, gap))
}

fn are_columns(rows: &[Row], gap: Gap) -> bool {
    let mut pieces: Vec<&Piece> = rows.iter().flatten().collect();
    pieces.sort_by_key(|piece| piece.order);
    let is_after = |piece: &&Piece| gap.is_before(piece);
    let width = |is_wanted: bool| {
        let side = pieces.iter().filter(|piece| is_after(piece) == is_wanted);
        let widths: Vec<usize> = side.map(|piece| piece.width()).collect();
        widths.iter().sum::<usize>() / widths.len().max(1)
    };
    let shorter = width(false).min(width(true));
    let changes = pieces.windows(2);
    let changes = changes.filter(|pair| is_after(&pair[0]) != is_after(&pair[1]));
    shorter >= COLUMN_CHARS || (shorter >= 8 && changes.count() <= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64) -> Vec<Glyph> {
        let place = |(index, c): (usize, char)| glyph(c, x + 5.0 * index as f64, y);
        text.chars().enumerate().map(place).collect()
    }

    fn glyph(c: char, x: f64, y: f64) -> Glyph {
        Glyph {
            text: c.to_string(),
            start: Vec2::new(x, y),
            end: Vec2::new(x + 5.0, y),
            direction: Vec2::new(1.0, 0.0),
            size: 10.0,
        }
    }

    #[test]
    fn spaces_are_found_by_distance() {
        let mut glyphs = line("ab", 0.0, 0.0);
        glyphs.extend(line("cd", 13.0, 0.0));
        glyphs.extend(line("ef", 60.0, 0.0));
        assert_eq!(text(glyphs), "ab cd  ef");
        let mut glyphs = line("漢", 0.0, 0.0);
        glyphs.extend(line("字", 9.0, 0.0));
        assert_eq!(text(glyphs), "漢字");
    }

    #[test]
    fn text_is_put_together_whatever_order_it_is_drawn_in() {
        let mut glyphs = line("second line", 0.0, 12.0);
        glyphs.extend(line("first line", 0.0, 0.0).into_iter().rev());
        glyphs.extend(line("next paragraph", 0.0, 40.0));
        assert_eq!(text(glyphs), "first line\nsecond line\n\nnext paragraph");
    }

    #[test]
    fn hebrew_is_turned_into_the_order_of_reading() {
        let shown = "(42 abc) םולש";
        let read = "שלום (42 abc)";
        assert_eq!(text(line(shown, 0.0, 0.0)), read);
        let drawn: Vec<Glyph> = line(shown, 0.0, 0.0).into_iter().rev().collect();
        assert_eq!(text(drawn), read);
        assert_eq!(text(line("only latin (1)", 0.0, 0.0)), "only latin (1)");
    }

    #[test]
    fn ligatures_are_spelled_out_and_unknown_characters_counted_once() {
        assert_eq!(text(line("e\u{FB00}ect", 0.0, 0.0)), "effect");
        assert_eq!(text(line("a\u{FFFD}\u{FFFD}b", 0.0, 0.0)), "a\u{FFFD}b");
    }

    #[test]
    fn text_at_an_angle_comes_after_the_rest() {
        let mut glyphs: Vec<Glyph> = line("axis", 0.0, 0.0);
        for (index, glyph) in glyphs.iter_mut().enumerate() {
            glyph.direction = Vec2::new(0.0, -1.0);
            glyph.start = Vec2::new(0.0, 100.0 - 5.0 * index as f64);
            glyph.end = glyph.start - Vec2::new(0.0, 5.0);
        }
        glyphs.extend(line("the text", 20.0, 0.0));
        assert_eq!(text(glyphs), "the text\n\naxis");
    }
}
