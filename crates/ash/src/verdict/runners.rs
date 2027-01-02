use std::collections::HashSet;

use super::reader::Kind;
use crate::cmdline::{Link, Redirect, Script, Simple, Step};
use crate::purpose::{self, Purpose, name_of, started};
use crate::text::Text;

#[derive(Debug, Clone)]
pub struct Runner {
    pub kinds: Vec<Kind>,
    pub is_wrapper: bool,
    pub runs_tests: bool,
    pub can_hide: bool,
    pub is_filtered: bool,
    pub is_fallback: bool,
    pub words: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Watched {
    pub runners: Vec<Runner>,
    pub prints_others: bool,
    pub is_clear: bool,
}

struct Part {
    link: Link,
    commands: Vec<Words>,
    hides_in_pipe: bool,
}

struct Words {
    words: Vec<String>,
    writes: Vec<String>,
    reads: Vec<String>,
}

impl Words {
    fn of(command: &Simple) -> Self {
        let path = |path: &Text| path.shown().into_owned();
        let redirects = command.redirects.iter();
        let writes = redirects.clone().filter_map(|redirect| match redirect {
            Redirect::Write { path: to, .. } => Some(path(to)),
            _ => None,
        });
        let reads = redirects.filter_map(|redirect| match redirect {
            Redirect::Read(from) => Some(path(from)),
            _ => None,
        });
        Self {
            writes: writes.collect(),
            reads: reads.collect(),
            words: command.argv.iter().map(path).collect(),
        }
    }

    fn loose(words: Vec<String>) -> Self {
        let mut found = Self {
            words: Vec::new(),
            writes: Vec::new(),
            reads: Vec::new(),
        };
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            let sign = word.trim_start_matches(|c: char| c.is_ascii_digit());
            let path = sign.trim_start_matches(['>', '<']);
            if path.len() == sign.len() {
                found.words.push(word);
                continue;
            }
            let file = match path.is_empty() {
                true => words.next().unwrap_or_default(),
                false => path.to_owned(),
            };
            match sign.starts_with('>') {
                true => found.writes.push(file),
                false => found.reads.push(file),
            }
        }
        found
    }

    fn shown(&self) -> Vec<&str> {
        self.words.iter().map(String::as_str).collect()
    }
}

fn parts(script: &Script) -> (Vec<Part>, bool) {
    let (mut found, mut is_clear) = (Vec::new(), true);
    for step in &script.steps {
        is_clear &= add(step, false, &mut found);
    }
    (found, is_clear)
}

fn add(step: &Step, is_in_shell: bool, found: &mut Vec<Part>) -> bool {
    if let [only] = &step.commands[..]
        && let Some(text) = text_of(only)
    {
        return add_text(&text, step.link, found);
    }
    found.push(Part {
        link: step.link,
        commands: step.commands.iter().map(Words::of).collect(),
        hides_in_pipe: is_in_shell,
    });
    true
}

fn add_text(text: &str, link: Link, found: &mut Vec<Part>) -> bool {
    let from = found.len();
    let is_clear = match Script::outline(text).filter(|_| cfg!(unix)) {
        Some(outline) => {
            let mut is_clear = true;
            for step in &outline.steps {
                is_clear &= add(step, true, found);
            }
            is_clear
        }
        None => {
            let pipelines = purpose::pipelines_of_text(text).into_iter();
            found.extend(pipelines.map(|(link, commands)| Part {
                link,
                commands: commands.into_iter().map(Words::loose).collect(),
                hides_in_pipe: true,
            }));
            false
        }
    };
    if let Some(first) = found.get_mut(from) {
        first.link = link;
    }
    is_clear
}

fn text_of(command: &Simple) -> Option<String> {
    if let Some(text) = &command.shell {
        return Some(text.shown().into_owned());
    }
    let words = Words::of(command);
    let words = words.shown();
    let [program, options @ ..] = started(&words) else {
        return None;
    };
    let is_shell = ["sh", "bash", "dash", "ksh", "zsh"].contains(&name_of(program));
    let is_text = |option: &&str| option.starts_with('-') && option.ends_with('c');
    let at = options.iter().position(is_text).filter(|_| is_shell)?;
    options.get(at + 1).map(|text| (*text).to_owned())
}

impl Watched {
    pub fn of(script: &Script) -> Self {
        let (parts, is_clear) = parts(script);
        let mut watched = Self {
            is_clear,
            ..Self::default()
        };
        let mut written: HashSet<String> = HashSet::new();
        let mut others = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let goes_on = parts[index + 1..]
                .iter()
                .any(|later| later.link != Link::IfOk);
            let known = watched.runners.len();
            for (at, command) in part.commands.iter().enumerate() {
                let is_last = at + 1 == part.commands.len();
                let Some(runner) = Runner::of(&command.shown()) else {
                    continue;
                };
                let is_cut = command.words.iter().any(|word| name_of(word) == "arc");
                let is_hidden = !is_clear || goes_on || part.hides_in_pipe && !is_last;
                watched.runners.push(Runner {
                    can_hide: runner.is_wrapper || is_hidden,
                    is_filtered: !is_last || is_cut || !command.writes.is_empty(),
                    is_fallback: part.link == Link::IfFailed,
                    ..runner
                });
            }
            if watched.runners.len() == known {
                others.push(part);
                continue;
            }
            for command in &part.commands {
                written.extend(command.writes.iter().map(|path| file_of(path)));
                if let Some((program, files)) = command.words.split_first()
                    && name_of(program) == "tee"
                {
                    written.extend(files.iter().map(|path| file_of(path)));
                }
            }
        }
        watched.prints_others = others.iter().any(|part| {
            let words = part.commands.iter();
            let mut words = words.flat_map(|command| command.words.iter().chain(&command.reads));
            let is_own = words.any(|word| written.contains(&file_of(word)));
            !is_own && prints_files(&part.commands[0].shown())
        });
        watched
    }
}

fn file_of(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

fn prints_files(words: &[&str]) -> bool {
    const PRINTERS: [&str; 41] = [
        "aed",
        "aho",
        "arc",
        "ard",
        "ash",
        "awk",
        "bat",
        "cat",
        "comm",
        "curl",
        "cut",
        "diff",
        "egrep",
        "fgrep",
        "gh",
        "glab",
        "grep",
        "head",
        "journalctl",
        "jq",
        "kubectl",
        "less",
        "more",
        "nl",
        "paste",
        "perl",
        "rg",
        "sed",
        "sort",
        "strings",
        "tac",
        "tail",
        "tr",
        "type",
        "uniq",
        "wget",
        "xargs",
        "xzcat",
        "zcat",
        "zgrep",
        "zstdcat",
    ];
    const SHOWS: [&str; 6] = ["blame", "diff", "grep", "log", "logs", "show"];
    let [program, args @ ..] = started(words) else {
        return false;
    };
    match name_of(program) {
        "git" | "jj" | "hg" | "docker" | "podman" | "make" | "npm" => {
            let mut plain = args.iter().filter(|arg| !arg.starts_with('-'));
            plain.any(|arg| SHOWS.contains(arg))
        }
        name => PRINTERS.contains(&name),
    }
}

impl Runner {
    fn of(words: &[&str]) -> Option<Self> {
        if purpose::of_words(words) != Purpose::Check {
            return None;
        }
        let words = without_python(started(words));
        let direct = direct(words);
        let is_make = matches!(
            words.first().map(|name| name_of(name)),
            Some("make" | "gmake")
        );
        let (kinds, is_wrapper, runs_tests) = match direct {
            Some((kinds, runs_tests)) => (kinds, false, runs_tests),
            None if is_make => (vec![Kind::Make], true, true),
            None => (Vec::new(), true, true),
        };
        Some(Self {
            kinds,
            is_wrapper,
            runs_tests,
            can_hide: true,
            is_filtered: false,
            is_fallback: false,
            words: words.iter().map(|word| (*word).to_owned()).collect(),
        })
    }

    pub fn plain(&self) -> impl Iterator<Item = &String> {
        let words = self.words.iter().skip(1);
        words.filter(|word| !word.starts_with(['-', '+']))
    }

    pub fn is_named_as_test(&self) -> bool {
        match self.is_wrapper {
            true => self
                .words
                .iter()
                .any(|word| purpose::is_named_as_test(word)),
            false => self.runs_tests,
        }
    }

    pub fn is_as_wide_as(&self, other: &Self) -> bool {
        const PARTS: [&str; 7] = [
            "--bin",
            "--bins",
            "--doc",
            "--example",
            "--lib",
            "--test",
            "--tests",
        ];
        let names = [self, other].map(|runner| runner.words.first().map(|name| name_of(name)));
        let is_part =
            |word: &&String| PARTS.contains(&word.as_str()) && !other.words.contains(word);
        names[0] == names[1]
            && !self.words.iter().any(|word| is_part(&word))
            && self
                .plain()
                .all(|word| other.plain().any(|other| is_within(other, word)))
    }

    pub fn is_whole_suite(&self) -> bool {
        let others = self.plain().filter(|word| *word != "run");
        let others = others.filter(|word| !purpose::is_named_as_test(word));
        self.is_wrapper && self.is_named_as_test() && others.count() == 0
    }

    pub fn is_another_than(&self, other: &Self) -> bool {
        let without = |one: &Self, other: &Self| -> Vec<String> {
            let words = one.words.iter();
            let words = words.filter(|word| !other.words.contains(word) && !word.starts_with('-'));
            words.cloned().collect()
        };
        let (own, others) = (without(self, other), without(other, self));
        let is_apart = |one: &String| !others.iter().any(|other| is_near(one, other));
        !own.is_empty() && !others.is_empty() && own.iter().all(is_apart)
    }
}

pub fn is_near(one: &str, other: &str) -> bool {
    is_within(one, other) || is_within(other, one)
}

pub fn is_within(inner: &str, outer: &str) -> bool {
    let bare = outer.trim_end_matches("...").trim_end_matches(['/', '\\']);
    let bare = bare.strip_prefix("./").unwrap_or(bare);
    let inner = inner.strip_prefix("./").unwrap_or(inner);
    if matches!(bare, "" | ".") {
        return true;
    }
    let rest = inner.strip_prefix(bare);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '\\', ':', '[']))
}

fn without_python<'a, 'b>(words: &'a [&'b str]) -> &'a [&'b str] {
    let is_python = |name: &str| name.starts_with("python") || name.starts_with("pypy");
    let is_it = words.first().is_some_and(|name| is_python(name_of(name)));
    let at = words
        .iter()
        .position(|word| *word == "-m")
        .filter(|_| is_it);
    at.map_or(words, |at| &words[at + 1..])
}

fn direct(words: &[&str]) -> Option<(Vec<Kind>, bool)> {
    let (program, args) = words.split_first()?;
    let name = name_of(program);
    let first = args.iter().find(|arg| !arg.starts_with(['-', '+']));
    let first = first.copied().unwrap_or_default();
    let has = |wanted: &[&str]| args.iter().any(|arg| wanted.contains(arg));
    let is_test = |words: &[&str]| words.iter().any(|word| purpose::is_named_as_test(word));
    Some(match name {
        "pytest" | "py.test" => (vec![Kind::Pytest], true),
        "unittest" => (vec![Kind::Unittest], true),
        "cargo" => match first {
            "t" | "test" => (vec![Kind::CargoBuild, Kind::Cargo], true),
            "nextest" => (vec![Kind::CargoBuild, Kind::Nextest], true),
            "b" | "build" | "c" | "check" | "clippy" | "doc" | "rustc" | "bench" => {
                (vec![Kind::CargoBuild], false)
            }
            _ => return None,
        },
        "go" => (vec![Kind::Go], first == "test"),
        "jest" => (vec![Kind::Jest], true),
        "vitest" => (vec![Kind::Vitest], true),
        "mocha" => (vec![Kind::Mocha], true),
        "playwright" => (vec![Kind::Playwright], first == "test"),
        "node" if has(&["--test"]) => (vec![Kind::Node], true),
        "bun" if first == "test" => (vec![Kind::Bun], true),
        "deno" if first == "test" => (vec![Kind::Deno], true),
        "rspec" => (vec![Kind::Counted], true),
        "phpunit" | "pest" => (vec![Kind::Phpunit], true),
        "ctest" => (vec![Kind::Ctest], true),
        "gradle" | "gradlew" => (vec![Kind::Gradle], is_test(args)),
        "mvn" | "mvnw" => (vec![Kind::Maven], is_test(args)),
        "dotnet" if first == "test" => (vec![Kind::Dotnet], true),
        "swift" | "xcodebuild" => (vec![Kind::Xctest, Kind::Swift, Kind::Xcode], is_test(args)),
        "tsc" | "vue-tsc" => (vec![Kind::Tsc], false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(line: &str) -> Runner {
        let words: Vec<&str> = line.split(' ').collect();
        Runner::of(&words).unwrap_or_else(|| panic!("{line}"))
    }

    #[test]
    fn what_runs_at_least_the_same_tests() {
        for (wide, narrow) in [
            ("pytest", "pytest -q tests/a.py"),
            ("pytest -q", "pytest tests/a.py::test_b"),
            ("pytest tests", "python3 -m pytest tests/a.py"),
            ("pytest ./tests/a.py", "pytest tests/a.py::test_b -x"),
            ("cargo test", "cargo test parse::header"),
            ("cargo test parse", "cargo test parse::header"),
            ("go test ./...", "go test ./a"),
            ("go test ./a/...", "go test ./a/b"),
            ("npx jest src", "jest src/a.test.js"),
        ] {
            assert!(runner(wide).is_as_wide_as(&runner(narrow)), "{wide}");
        }
        for (other, one) in [
            ("pytest tests/a.py", "pytest tests/b.py"),
            ("pytest tests/a.py", "pytest"),
            ("pytest -k a", "pytest tests/b.py"),
            ("cargo test --lib", "cargo test parse"),
            ("cargo test -p a", "cargo test -p b"),
            ("go test ./a", "go test ./ab"),
            ("npx jest", "pytest"),
        ] {
            assert!(!runner(other).is_as_wide_as(&runner(one)), "{other}");
        }
        for line in [
            "npm test",
            "make test",
            "npm run test:unit",
            "./run-tests.sh",
        ] {
            assert!(runner(line).is_whole_suite(), "{line}");
        }
        for line in [
            "npm test a.js",
            "make build",
            "./run-tests.sh a",
            "pytest",
            "npm run build",
        ] {
            assert!(!runner(line).is_whole_suite(), "{line}");
        }
    }
}
