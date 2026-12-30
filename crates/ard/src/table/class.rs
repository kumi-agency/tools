#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Empty,
    Integer,
    Number,
    Digits,
    Boolean,
    Date,
    DateTime,
    Time,
    Text,
}

pub const CLASSES: usize = 9;

const MAX_DIGITS: usize = 18;

pub fn is_missing(value: &str) -> bool {
    matches!(value, "NA" | "N/A" | "n/a" | "NaN" | "nan" | "None" | "-")
}

pub fn is_null(value: &str) -> bool {
    matches!(value, "\\N" | "NULL" | "null" | "#N/A")
}

pub fn class(value: &str) -> Class {
    let bytes = value.as_bytes();
    let Some(first) = bytes.first() else {
        return Class::Empty;
    };
    if !first.is_ascii_digit() && !matches!(first, b'-' | b'+' | b'.') {
        let is_boolean = value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false");
        return if is_boolean {
            Class::Boolean
        } else {
            Class::Text
        };
    }
    let unsigned = &bytes[usize::from(matches!(first, b'-' | b'+'))..];
    if unsigned.is_empty() {
        return Class::Text;
    }
    if unsigned.iter().all(u8::is_ascii_digit) {
        let is_code = (unsigned.len() > 1 && unsigned[0] == b'0') || unsigned.len() > MAX_DIGITS;
        return if is_code {
            Class::Digits
        } else {
            Class::Integer
        };
    }
    if is_number(unsigned) || is_grouped(unsigned) {
        return Class::Number;
    }
    if let Some(rest) = after_date(bytes) {
        return match rest {
            [] => Class::Date,
            [b'T' | b't' | b' ', time @ ..] if after_time(time).is_some() => Class::DateTime,
            _ => Class::Text,
        };
    }
    match after_time(bytes) {
        Some(_) => Class::Time,
        None => Class::Text,
    }
}

fn is_number(bytes: &[u8]) -> bool {
    let mut has_digit = false;
    let mut has_point = false;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'0'..=b'9' => has_digit = true,
            b'.' | b',' if !has_point => has_point = true,
            b'e' | b'E' if has_digit => {
                let rest = &bytes[at + 1..];
                let rest = rest
                    .strip_prefix(b"-")
                    .or(rest.strip_prefix(b"+"))
                    .unwrap_or(rest);
                return !rest.is_empty() && rest.iter().all(u8::is_ascii_digit);
            }
            _ => return false,
        }
        at += 1;
    }
    has_digit && has_point && !bytes.ends_with(b",")
}

fn is_grouped(bytes: &[u8]) -> bool {
    let whole = bytes.split(|byte| *byte == b'.').next().unwrap_or(bytes);
    let decimals = &bytes[whole.len()..];
    let mut groups = whole.split(|byte| *byte == b',');
    let first = groups.next().unwrap_or_default();
    let are_digits = |part: &[u8]| part.iter().all(u8::is_ascii_digit);
    (1..=3).contains(&first.len())
        && whole.len() > first.len()
        && are_digits(first)
        && groups.all(|group| group.len() == 3 && are_digits(group))
        && are_digits(decimals.get(1..).unwrap_or_default())
}

pub fn amount(value: &str) -> Option<f64> {
    let unsigned = value.trim_start_matches(['-', '+']);
    if is_grouped(unsigned.as_bytes()) {
        return value.replace(',', "").parse().ok();
    }
    value.replace(',', ".").parse().ok()
}

fn digits(bytes: &[u8], range: std::ops::RangeInclusive<usize>) -> Option<&[u8]> {
    let count = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    range.contains(&count).then(|| &bytes[count..])
}

fn after_date(bytes: &[u8]) -> Option<&[u8]> {
    let after_first = digits(bytes, 1..=4)?;
    let mark = *after_first
        .first()
        .filter(|mark| matches!(mark, b'-' | b'/' | b'.'))?;
    let after_second = digits(&after_first[1..], 1..=2)?.strip_prefix(&[mark])?;
    let rest = digits(after_second, 1..=4)?;
    let first = bytes.len() - after_first.len();
    let last = after_second.len() - rest.len();
    let is_date = match first {
        4 => last <= 2,
        1 | 2 => last == 4 || (last == 2 && mark != b'.'),
        _ => false,
    };
    is_date.then_some(rest)
}

fn after_time(bytes: &[u8]) -> Option<&[u8]> {
    let rest = digits(bytes, 1..=2)?.strip_prefix(b":")?;
    let rest = digits(rest, 2..=2)?;
    let is_rest = |byte: &u8| {
        byte.is_ascii_digit()
            || matches!(
                byte,
                b':' | b'.'
                    | b','
                    | b'+'
                    | b'-'
                    | b' '
                    | b'Z'
                    | b'z'
                    | b'U'
                    | b'T'
                    | b'C'
                    | b'A'
                    | b'P'
                    | b'M'
            )
    };
    rest.iter().all(is_rest).then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_with_commas_are_read_as_they_are_meant() {
        for (value, wanted) in [
            ("1,234", 1234.0),
            ("1,5", 1.5),
            ("-1,234.5", -1234.5),
            ("+3", 3.0),
        ] {
            assert_eq!(amount(value), Some(wanted), "{value}");
        }
    }

    #[test]
    fn values_are_told_apart() {
        for (value, wanted) in [
            ("", Class::Empty),
            ("0", Class::Integer),
            ("-12", Class::Integer),
            ("007", Class::Digits),
            ("12345678901234567890", Class::Digits),
            ("1.5", Class::Number),
            ("-.5e-3", Class::Number),
            ("1,5", Class::Number),
            ("1,", Class::Text),
            ("1,234,567.89", Class::Number),
            ("1,23,4", Class::Text),
            ("1.2.3", Class::Text),
            ("31.12.2026", Class::Date),
            ("2026-1-5", Class::Date),
            ("090-1234-5678", Class::Text),
            ("1.2.3.4", Class::Text),
            ("TRUE", Class::Boolean),
            ("2026-12-30", Class::Date),
            ("12/30/26", Class::Date),
            ("2026-12-30T10:20:30Z", Class::DateTime),
            ("2026-12-30 10:20:30.123+09:00", Class::DateTime),
            ("9:30", Class::Time),
            ("9:30 PM", Class::Time),
            ("2026-12-30x", Class::Text),
            ("-", Class::Text),
            ("+81 3 1234", Class::Text),
            ("漢字", Class::Text),
        ] {
            assert_eq!(class(value), wanted, "{value}");
        }
    }
}
