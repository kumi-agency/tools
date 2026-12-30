use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};

use super::class::{CLASSES, Class, amount, class, is_missing, is_null};
use crate::budget::elide_middle;
use crate::reader::{on_one_line, plural};

const MAX_VALUES: usize = 8;
const MAX_VALUE: usize = 24;
const MIN_REPEATED: usize = 3;
const LONG: usize = 100;
const MOSTLY: usize = 90;
const PRIVATE: [&str; 18] = [
    "password",
    "passwd",
    "passcode",
    "secret",
    "token",
    "apikey",
    "privatekey",
    "credential",
    "ssn",
    "cvv",
    "cardnumber",
    "creditcard",
    "salt",
    "hash",
    "密码",
    "密钥",
    "身份证",
    "パスワード",
];

#[derive(Debug, Clone)]
pub struct Column {
    counts: [usize; CLASSES],
    first_lines: [usize; CLASSES],
    missing: usize,
    missing_word: String,
    range: Option<(f64, f64)>,
    shown_range: (String, String),
    dates: Option<(String, String)>,
    has_plain_dates: bool,
    example: String,
    values: Vec<String>,
    has_more_values: bool,
    seen: Option<HashSet<u64>>,
    longest: usize,
    is_private: bool,
}

impl Column {
    pub fn new(name: &str) -> Self {
        let plain: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
        let plain = plain.to_lowercase();
        Self {
            counts: [0; CLASSES],
            first_lines: [0; CLASSES],
            missing: 0,
            missing_word: String::new(),
            range: None,
            shown_range: Default::default(),
            dates: None,
            has_plain_dates: true,
            example: String::new(),
            values: Vec::new(),
            has_more_values: false,
            seen: Some(HashSet::new()),
            longest: 0,
            is_private: PRIVATE.iter().any(|word| plain.contains(word))
                || matches!(plain.as_str(), "pin" | "key" | "pwd"),
        }
    }

    pub fn add(&mut self, value: &str, line: usize, hasher: &RandomState) {
        let class = match class(value) {
            Class::Text if is_null(value) => {
                value.clone_into(&mut self.missing_word);
                Class::Empty
            }
            class => class,
        };
        let index = class as usize;
        if self.counts[index] == 0 {
            self.first_lines[index] = line;
        }
        self.counts[index] += 1;
        if class == Class::Empty {
            return;
        }
        if class == Class::Text && is_missing(value) {
            if self.missing_word.is_empty() {
                value.clone_into(&mut self.missing_word);
            }
            self.missing += 1;
        }
        if let Some(seen) = &mut self.seen
            && !seen.insert(hasher.hash_one(value))
        {
            self.seen = None;
        }
        match class {
            Class::Integer | Class::Number => self.add_number(value),
            Class::Date | Class::DateTime => self.add_date(value),
            _ => {}
        }
        if value.len() > self.longest {
            self.longest = self.longest.max(value.chars().count());
        }
        if !self.has_more_values && !self.values.iter().any(|known| known == value) {
            if self.values.len() < MAX_VALUES && value.chars().count() <= MAX_VALUE {
                self.values.push(value.to_owned());
            } else {
                self.has_more_values = true;
            }
        }
    }

    fn add_number(&mut self, value: &str) {
        let Some(number) = amount(value) else { return };
        let (low, high) = self.range.unwrap_or((f64::INFINITY, f64::NEG_INFINITY));
        if number < low {
            value.clone_into(&mut self.shown_range.0);
        }
        if number > high {
            value.clone_into(&mut self.shown_range.1);
        }
        self.range = Some((low.min(number), high.max(number)));
    }

    fn add_date(&mut self, value: &str) {
        if self.example.is_empty() {
            value.clone_into(&mut self.example);
        }
        let is_plain = value.bytes().take(4).all(|byte| byte.is_ascii_digit())
            && value.as_bytes().get(7) == value.as_bytes().get(4);
        self.has_plain_dates &= is_plain;
        if !self.has_plain_dates {
            return;
        }
        match &mut self.dates {
            None => self.dates = Some((value.to_owned(), value.to_owned())),
            Some((low, high)) => {
                if value < low.as_str() {
                    value.clone_into(low);
                }
                if value > high.as_str() {
                    value.clone_into(high);
                }
            }
        }
    }

    fn count(&self, class: Class) -> usize {
        self.counts[class as usize]
    }

    fn filled(&self) -> usize {
        self.counts[1..].iter().sum()
    }

    fn main_class(&self) -> (Class, usize) {
        let numbers = self.count(Class::Integer) + self.count(Class::Number);
        let digits = self.count(Class::Integer) + self.count(Class::Digits);
        let dates = self.count(Class::Date) + self.count(Class::DateTime);
        let or = |class: Class, other: Class| {
            if self.count(class) > 0 { class } else { other }
        };
        let groups = [
            (or(Class::Number, Class::Integer), numbers),
            (or(Class::Digits, Class::Integer), digits),
            (or(Class::DateTime, Class::Date), dates),
            (Class::Time, self.count(Class::Time)),
            (Class::Boolean, self.count(Class::Boolean)),
        ];
        let best = groups.into_iter().rev().max_by_key(|(_, count)| *count);
        let (class, count) = best.unwrap_or((Class::Text, 0));
        let told = self.filled() - self.missing;
        if count > 0 && count * 100 >= told * MOSTLY {
            (class, count)
        } else {
            (Class::Text, self.filled())
        }
    }

    pub fn described(&self) -> String {
        let filled = self.filled();
        if filled == 0 {
            return "empty".to_owned();
        }
        let (class, count) = self.main_class();
        let is_text = class == Class::Text;
        let empty = self.count(Class::Empty) + if is_text { 0 } else { self.missing };
        let mut parts = vec![self.kind(class)];
        if self.seen.is_some()
            && filled > 1
            && class != Class::Number
            && (is_text || self.missing == 0)
        {
            parts.push("unique".to_owned());
        }
        if is_text && self.longest > LONG {
            parts.push(format!("up to {} characters", self.longest));
        }
        if empty > 0 {
            let word = match self.missing_word.as_str() {
                word if word.is_empty() || (is_text && !is_null(word)) => String::new(),
                word => format!(" ({word})"),
            };
            parts.push(format!("{empty} empty{word}"));
        }
        let others = filled - count - if is_text { 0 } else { self.missing };
        if others > 0 {
            let line = self.first_other(class);
            parts.push(format!(
                "{} from line {line} on",
                plural(others, "other value")
            ));
        }
        parts.join(", ")
    }

    fn first_other(&self, class: Class) -> usize {
        let is_like = |other: usize| {
            let like: &[Class] = match class {
                Class::Number | Class::Integer => &[Class::Integer, Class::Number],
                Class::Digits => &[Class::Integer, Class::Digits],
                Class::Date | Class::DateTime => &[Class::Date, Class::DateTime],
                Class::Time => &[Class::Time],
                _ => &[Class::Boolean],
            };
            like.iter().any(|like| *like as usize == other)
        };
        let others = (1..CLASSES).filter(|other| !is_like(*other) && self.counts[*other] > 0);
        others
            .map(|other| self.first_lines[other])
            .min()
            .unwrap_or(0)
    }

    fn kind(&self, class: Class) -> String {
        let is_repeated = self.filled() >= MIN_REPEATED * self.values.len();
        let shown = |value: &String| elide_middle(&on_one_line(value), MAX_VALUE).into_owned();
        let between = |name: &str, low: &String, high: &String| match low == high {
            _ if self.is_private => name.to_owned(),
            true => format!("{name} {low}"),
            false => format!("{name} {low} to {high}"),
        };
        match class {
            Class::Integer | Class::Number => {
                let name = if class == Class::Integer {
                    "integer"
                } else {
                    "number"
                };
                let (low, high) = &self.shown_range;
                between(name, low, high)
            }
            Class::Date | Class::DateTime => {
                let name = if class == Class::Date {
                    "date"
                } else {
                    "datetime"
                };
                match &self.dates {
                    Some((low, high)) if self.has_plain_dates => between(name, low, high),
                    _ if self.is_private => name.to_owned(),
                    _ => format!("{name} such as {}", shown(&self.example)),
                }
            }
            Class::Digits => "digits".to_owned(),
            Class::Time => "time".to_owned(),
            Class::Boolean => {
                let values: Vec<String> = self.values.iter().map(shown).collect();
                values.join(", ")
            }
            Class::Text | Class::Empty => {
                if self.has_more_values || !is_repeated || self.is_private {
                    return "text".to_owned();
                }
                let mut values: Vec<String> = self.values.iter().map(shown).collect();
                values.sort_unstable();
                format!("text: {}", values.join(" | "))
            }
        }
    }

    pub fn is_like(&self, other: &Self) -> bool {
        self.main_class().0 == other.main_class().0
    }
}
