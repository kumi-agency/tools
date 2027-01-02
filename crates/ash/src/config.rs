use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::model::Error;

const DEFAULT_MAX_CHARS: usize = 8000;
pub const RANGE_MAX_CHARS: usize = 30_000;
const DEFAULT_MAX_TOTAL_CHARS: usize = 24_000;
const DEFAULT_CONCURRENCY: usize = 4;
const DEFAULT_DETACH_AFTER: Duration = Duration::from_secs(15);
pub const DEFAULT_JOB_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(110);
pub const DEFAULT_WAIT: Duration = Duration::from_secs(110);
pub const DEFAULT_READY_WAIT: Duration = Duration::from_secs(30);
const DEFAULT_SCRIPT_MEMORY_MB: usize = 64;
pub const ROTATE_AT: u64 = 50 << 20;
pub const DEFAULT_SESSION_TTL: Duration = Duration::from_secs(12 * 3600);
pub const LOG_LIMIT: u64 = 1 << 30;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_chars: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_total_chars: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detach_after: Option<Duration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Duration>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fail_fast: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_failures: bool,
}

impl Overrides {
    pub fn or(self, others: Self) -> Self {
        Self {
            max_chars: self.max_chars.or(others.max_chars),
            max_total_chars: self.max_total_chars.or(others.max_total_chars),
            concurrency: self.concurrency.or(others.concurrency),
            detach_after: self.detach_after.or(others.detach_after),
            timeout: self.timeout.or(others.timeout),
            fail_fast: self.fail_fast || others.fail_fast,
            allow_failures: self.allow_failures || others.allow_failures,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub max_chars: usize,
    pub max_total_chars: usize,
    pub chosen_chars: usize,
    pub chosen_total_chars: usize,
    pub concurrency: usize,
    pub detach_after: Option<Duration>,
    pub timeout: Option<Duration>,
    pub fail_fast: bool,
}

pub fn variable(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

impl Config {
    pub fn resolve(
        given: &Overrides,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, Error> {
        let number = |given, name: &str, default: usize| number_or(given, name, default, &env);
        let chars = |default| number(given.max_chars, "ASH_MAX_CHARS", default);
        let total_chars = |default| number(given.max_total_chars, "ASH_MAX_TOTAL_CHARS", default);
        let is_set = |duration: &Duration| !duration.is_zero();
        let detach_after = match given.detach_after {
            Some(time) => time,
            None => from_env(&env, "ASH_DETACH_AFTER", DEFAULT_DETACH_AFTER, parse_switch)?,
        };
        let detach_after = Some(detach_after).filter(is_set);
        let timeout = match (given.timeout, detach_after) {
            (Some(timeout), _) => timeout,
            (None, Some(_)) => job_timeout(&env)?.unwrap_or_default(),
            (None, None) => from_env(&env, "ASH_TIMEOUT", DEFAULT_TIMEOUT, parse_duration)?,
        };
        Ok(Self {
            max_chars: chars(DEFAULT_MAX_CHARS)?,
            max_total_chars: total_chars(DEFAULT_MAX_TOTAL_CHARS)?,
            chosen_chars: chars(RANGE_MAX_CHARS)?,
            chosen_total_chars: total_chars(RANGE_MAX_CHARS)?,
            concurrency: number(given.concurrency, "ASH_CONCURRENCY", DEFAULT_CONCURRENCY)?,
            detach_after,
            timeout: Some(timeout).filter(is_set),
            fail_fast: given.fail_fast,
        })
    }
}

pub fn max_chars(
    given: &Overrides,
    env: impl Fn(&str) -> Option<OsString>,
    default: usize,
) -> Result<usize, Error> {
    number_or(given.max_chars, "ASH_MAX_CHARS", default, env)
}

fn number_or(
    given: Option<NonZeroUsize>,
    name: &str,
    default: usize,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<usize, Error> {
    match given {
        Some(value) => Ok(value.get()),
        None => from_env(env, name, default, |text| {
            parse_limit(text).map(NonZeroUsize::get)
        }),
    }
}

fn from_env<T>(
    env: impl Fn(&str) -> Option<OsString>,
    name: &str,
    default: T,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Result<T, Error> {
    let Some(value) = env(name) else {
        return Ok(default);
    };
    let text = value.to_string_lossy();
    parse(&text)
        .map_err(|reason| Error::usage(format!("invalid value '{text}' for {name}: {reason}")))
}

pub fn session_ttl(env: impl Fn(&str) -> Option<OsString>) -> Result<Option<Duration>, Error> {
    let parse = |text: &str| parse_switch(text).map(Some);
    from_env(env, "ASH_SESSION_TTL", None, parse)
}

pub fn job_timeout(env: impl Fn(&str) -> Option<OsString>) -> Result<Option<Duration>, Error> {
    let timeout = from_env(env, "ASH_JOB_TIMEOUT", DEFAULT_JOB_TIMEOUT, parse_duration)?;
    Ok(Some(timeout).filter(|timeout| !timeout.is_zero()))
}

pub fn script_memory(env: impl Fn(&str) -> Option<OsString>) -> Result<usize, Error> {
    let megabytes = from_env(env, "ASH_JS_MEM_MB", DEFAULT_SCRIPT_MEMORY_MB, |text| {
        parse_limit(text).map(NonZeroUsize::get)
    })?;
    Ok(megabytes.saturating_mul(1 << 20))
}

pub fn compares(env: impl Fn(&str) -> Option<OsString>) -> Result<bool, Error> {
    from_env(env, "ASH_DIFF", true, |text| match text {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("expected on or off".to_owned()),
    })
}

pub fn parse_switch(text: &str) -> Result<Duration, String> {
    match text {
        "off" => Ok(Duration::ZERO),
        text => parse_duration(text).map_err(|reason| reason + ", or off"),
    }
}

pub fn parse_limit(text: &str) -> Result<NonZeroUsize, String> {
    text.parse()
        .map_err(|_| "expected a whole number of at least 1".to_owned())
}

pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let digits = text.find(|c: char| !c.is_ascii_digit());
    let (number, unit) = text.split_at(digits.unwrap_or(text.len()));
    let millis = match unit {
        "ms" => Some(1),
        "" | "s" => Some(1000),
        "m" => Some(60_000),
        "h" => Some(3_600_000),
        _ => None,
    };
    let number: Option<u64> = number.parse().ok();
    let total = millis.and_then(|millis| number?.checked_mul(millis));
    let total = total.filter(|total| *total <= 100 * 365 * 24 * 3_600_000);
    total
        .map(Duration::from_millis)
        .ok_or_else(|| "expected a duration such as 500ms, 15s, 2m or 1h".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| value.into())
        }
    }

    #[test]
    fn durations_have_units() {
        let millis = |text| parse_duration(text).map(|duration| duration.as_millis());
        for (text, expected) in [
            ("500ms", 500),
            ("15s", 15_000),
            ("15", 15_000),
            ("2m", 120_000),
            ("1h", 3_600_000),
            ("0", 0),
        ] {
            assert_eq!(millis(text), Ok(expected), "{text}");
        }
        for text in [
            "",
            "s",
            "-1",
            "1.5s",
            "1 s",
            "1d",
            "1S",
            "99999999999999999h",
        ] {
            assert!(parse_duration(text).is_err(), "{text}");
        }
    }

    #[test]
    fn options_beat_variables_and_variables_beat_defaults() {
        let vars = [("ASH_MAX_CHARS", "500"), ("ASH_JOB_TIMEOUT", "0")];
        let config = Config::resolve(&Overrides::default(), env_of(&vars)).unwrap();
        assert_eq!((config.max_chars, config.timeout), (500, None));
        assert_eq!(config.chosen_chars, 500);
        assert_eq!(config.chosen_total_chars, RANGE_MAX_CHARS);
        assert_eq!(config.detach_after, Some(DEFAULT_DETACH_AFTER));
        let vars = [vars[1], ("ASH_DETACH_AFTER", "off"), ("ASH_TIMEOUT", "7")];
        let config = Config::resolve(&Overrides::default(), env_of(&vars)).unwrap();
        assert_eq!(config.detach_after, None);
        assert_eq!(config.timeout, Some(Duration::from_secs(7)));
        assert_eq!(config.concurrency, DEFAULT_CONCURRENCY);
        let given = Overrides {
            max_chars: NonZeroUsize::new(70),
            timeout: Some(Duration::from_secs(3)),
            ..Overrides::default()
        };
        let config = Config::resolve(&given, env_of(&[("ASH_MAX_CHARS", "x")])).unwrap();
        assert_eq!(config.max_chars, 70);
        assert_eq!(config.timeout, Some(Duration::from_secs(3)));
    }

    #[test]
    fn an_invalid_variable_is_named() {
        for name in [
            "ASH_MAX_CHARS",
            "ASH_MAX_TOTAL_CHARS",
            "ASH_CONCURRENCY",
            "ASH_DETACH_AFTER",
            "ASH_JOB_TIMEOUT",
        ] {
            let vars = [(name, "many")];
            let error = Config::resolve(&Overrides::default(), env_of(&vars)).unwrap_err();
            assert!(error.message.contains(name), "{}", error.message);
        }
    }
}
