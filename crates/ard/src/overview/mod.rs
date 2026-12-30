mod names;
mod plan;
mod tree;

use std::ffi::OsString;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{Config, Overrides};
use crate::encoding;
use crate::files::{Filter, in_parallel};
use crate::model::{Envelope, Error, ErrorCode};
use crate::reader::{
    cannot_read, header_path, on_one_line, path_on_one_line, plural, truncation_note,
};
use crate::resume::{command_line, json_args, outline_args, push_limits};
use crate::syntax;

use names::{Names, Shown};
use plan::{Entry, Item, OTHERS, Plan, closed_line, heading, name_of};
use tree::{Directory, File, Tree};

const MAX_PARSED: usize = 1024 * 1024;
const MAX_COUNTED: u64 = 20 * 1024 * 1024;
const MIN_ROOM: usize = 8;
const MINIFIED: usize = 400;
const LINE_PART: usize = 2;
const SEPARATOR: &str = " | ";

#[derive(Debug, Serialize)]
pub struct OverviewData {
    pub path: String,
    pub total_files: usize,
    pub total_lines: Option<usize>,
    pub skipped: usize,
    pub remaining: usize,
    pub files: Vec<FileData>,
    pub groups: Vec<GroupData>,
    pub directories: Vec<DirectoryData>,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct FileData {
    pub path: String,
    pub lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub symbols: Vec<SymbolNames>,
    pub more_symbols: usize,
}

#[derive(Debug, Serialize)]
pub struct SymbolNames {
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct GroupData {
    pub directory: String,
    pub extension: String,
    pub files: usize,
}

#[derive(Debug, Serialize)]
pub struct DirectoryData {
    pub path: String,
    pub files: usize,
    pub types: Vec<TypeCount>,
}

#[derive(Debug, Serialize)]
pub struct TypeCount {
    pub extension: String,
    pub files: usize,
}

#[derive(Debug)]
pub struct Overview {
    pub data: OverviewData,
    body: String,
    filter: Filter,
    pub(crate) next_skip: Option<usize>,
    closed: Option<PathBuf>,
    only_ignored: bool,
}

#[derive(Debug, Default)]
struct Facts {
    lines: Option<usize>,
    names: Names,
    error: Option<String>,
}

pub fn overview(
    root: &Path,
    skip: usize,
    filter: Filter,
    config: &Config,
) -> Result<Overview, Error> {
    fs::read_dir(root).map_err(|error| cannot_read(root, &error))?;
    let tree = Tree::read(root, filter);
    let budget = config.max_chars.get();
    let plan = Plan::new(&tree, budget);
    let total = plan.entries.len();
    if skip > 0 && skip >= total {
        let lines = plural(total, "line");
        let message = format!(
            "cannot skip {skip}: the overview of '{}' has {lines}",
            root.display()
        );
        return Err(Error::new(ErrorCode::Usage, message));
    }
    let (page, cost) = plan.page(skip, budget);
    let files: Vec<&File> = page.iter().flat_map(|entry| entry.item.files()).collect();
    let sources = files
        .iter()
        .filter(|file| file.language.is_some())
        .count()
        .max(1);
    let wants_names = budget.saturating_sub(cost) / sources >= MIN_ROOM;
    let facts = in_parallel(&files, |file| Facts::of(file, wants_names));

    let lists_all = plan.lists_all() && page.len() == total;
    let counted = facts.iter().filter_map(|facts| facts.lines).sum();
    let mut data = OverviewData {
        path: root.to_string_lossy().into_owned(),
        total_files: tree.root.total,
        total_lines: lists_all.then_some(counted),
        skipped: skip,
        remaining: total - skip - page.len(),
        files: Vec::new(),
        groups: Vec::new(),
        directories: Vec::new(),
        unreadable: tree.unreadable.clone(),
    };
    let errors = facts.iter().filter_map(|facts| facts.error.clone());
    data.unreadable.extend(errors);
    let body = render(&tree.root, page, &files, &facts, config, &mut data);
    let shown = skip + page.len();
    let is_ignoring = || {
        let all = Filter {
            no_ignore: true,
            ..filter
        };
        tree.root.total == 0 && !filter.no_ignore && Tree::read(root, all).root.total > 0
    };
    Ok(Overview {
        only_ignored: is_ignoring(),
        next_skip: (shown < total).then_some(shown),
        closed: largest_closed(page).map(|directory| directory.path.clone()),
        data,
        body,
        filter,
    })
}

fn largest_closed<'a>(page: &[Entry<'a>]) -> Option<&'a Directory> {
    let closed = page.iter().filter_map(|entry| match entry.item {
        Item::Closed(directory) => Some(directory),
        _ => None,
    });
    let weight = |directory: &&Directory| (!directory.is_secondary, directory.sources);
    closed.rev().max_by_key(weight)
}

impl<'a> Item<'a> {
    fn files(&self) -> Vec<&'a File> {
        match self {
            Self::Source(file) => vec![*file],
            Self::Others(others) => others.files.clone(),
            Self::Closed(_) => Vec::new(),
        }
    }
}

impl Facts {
    fn of(file: &File, wants_names: bool) -> Self {
        if file.link.is_some() {
            return Self::default();
        }
        let is_countable = |kind: fs::Metadata| kind.len() <= MAX_COUNTED;
        let bytes = match fs::metadata(&file.path).map(is_countable) {
            Ok(false) => return Self::default(),
            Ok(true) => fs::read(&file.path),
            Err(error) => Err(error),
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                let error = format!("{}: {error}", file.path.display());
                return Self {
                    error: Some(error),
                    ..Self::default()
                };
            }
        };
        let wants_names = wants_names && file.language.is_some() && bytes.len() <= MAX_PARSED;
        let is_plain = encoding::sniff_bytes(&bytes).is_some_and(|encoding| encoding.is_utf8());
        if is_plain && !wants_names {
            let lines = bytes.iter().filter(|byte| **byte == b'\n').count();
            let open_line = bytes.last().is_some_and(|last| *last != b'\n');
            return Self {
                lines: Some(lines + usize::from(open_line)),
                ..Self::default()
            };
        }
        let Some((text, ..)) = encoding::decode_bytes(&bytes) else {
            return Self::default();
        };
        let lines = text.lines().count();
        let mut facts = Self {
            lines: Some(lines),
            ..Self::default()
        };
        if wants_names
            && text.len() / lines.max(1) <= MINIFIED
            && let Ok(parsed) = syntax::parse_text(&file.path, &text)
        {
            let stem = file.path.file_stem().unwrap_or_default();
            facts.names = Names::new(&parsed.symbols, parsed.language, &stem.to_string_lossy());
        }
        facts
    }
}

fn render(
    root: &Directory,
    page: &[Entry],
    files: &[&File],
    facts: &[Facts],
    config: &Config,
    data: &mut OverviewData,
) -> String {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let mut lines: Vec<String> = Vec::new();
    let mut named: Vec<(usize, &Names, usize)> = Vec::new();
    let mut last = &root.path;
    let mut read = files.iter().zip(facts);
    for Entry { directory, item } in page {
        if let Item::Closed(directory) = item {
            lines.push(closed_line(directory));
            let types = directory.main_types().into_iter();
            data.directories.push(DirectoryData {
                path: text(&directory.path),
                files: directory.total,
                types: types
                    .map(|(extension, files)| TypeCount {
                        extension: extension.to_owned(),
                        files,
                    })
                    .collect(),
            });
            continue;
        }
        if last != &directory.path {
            lines.push(heading(directory));
            last = &directory.path;
        }
        let first = data.files.len();
        let mut parts: Vec<String> = Vec::new();
        for (file, facts) in read.by_ref().take(item.files().len()) {
            let mut part = name_of(file);
            if let Some(link) = &file.link {
                part += &format!(" -> {}", on_one_line(&link.to_string_lossy()));
            } else if let Some(lines) = facts.lines {
                part += &format!(" {lines}");
            }
            parts.push(part);
            data.files.push(FileData {
                path: text(&file.path),
                lines: facts.lines,
                link: file.link.as_deref().map(text),
                symbols: Vec::new(),
                more_symbols: 0,
            });
            if file.language.is_some() && !facts.names.is_empty() {
                named.push((lines.len(), &facts.names, first));
            }
        }
        if let Item::Others(others) = item {
            for (extension, count) in &others.groups {
                parts.push(match *extension {
                    "" => format!("{count} without extension"),
                    extension => format!("{count} .{extension}"),
                });
                data.groups.push(GroupData {
                    directory: text(&directory.path),
                    extension: (*extension).to_owned(),
                    files: *count,
                });
            }
            lines.push(format!("{OTHERS}{}", parts.join(", ")));
        } else {
            lines.push(parts.concat());
        }
    }
    add_names(&mut lines, &named, config, data);
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn add_names(
    lines: &mut [String],
    named: &[(usize, &Names, usize)],
    config: &Config,
    data: &mut OverviewData,
) {
    let chars = |line: &String| line.chars().count();
    let used: usize = lines.iter().map(|line| chars(line) + 1).sum();
    let room = config.max_chars.get().saturating_sub(used);
    let longest = config.max_line_len.get() / LINE_PART;
    let shown = |limit: usize| -> Vec<Shown> {
        let fit = named.iter().map(|(line, names, _)| {
            let before = chars(&lines[*line]) + SEPARATOR.len();
            names.fitting(limit.min(longest.saturating_sub(before)))
        });
        fit.collect()
    };
    let cost = |shown: &[Shown]| -> usize {
        let used = shown.iter().filter(|shown| shown.count > 0);
        used.map(|shown| shown.chars + SEPARATOR.len()).sum()
    };
    let (mut low, mut high) = (0, longest + 1);
    while high - low > 1 {
        let middle = low.midpoint(high);
        if cost(&shown(middle)) <= room {
            low = middle;
        } else {
            high = middle;
        }
    }
    for ((line, names, file), shown) in named.iter().zip(shown(low)) {
        let file = &mut data.files[*file];
        file.more_symbols = names.left_out(shown);
        if shown.count == 0 {
            continue;
        }
        let _ = write!(lines[*line], "{SEPARATOR}{}", names.to_text(shown));
        let list = names.list(shown).into_iter();
        file.symbols = list
            .map(|(name, members)| SymbolNames {
                name: name.to_owned(),
                members: members.into_iter().map(str::to_owned).collect(),
            })
            .collect();
    }
}

impl Overview {
    pub(crate) fn chars(&self) -> usize {
        self.body.chars().count()
    }

    pub fn to_text(&self, path: &Path, limits: &Overrides) -> String {
        let mut out = self.section(path);
        if let Some(command) = self.next(path, limits).and_then(|args| command_line(&args)) {
            let _ = writeln!(out, "next: {command}");
        }
        out
    }

    pub(crate) fn section(&self, path: &Path) -> String {
        let data = &self.data;
        let mut size = match data.total_files {
            0 => "no files".to_owned(),
            files => plural(files, "file"),
        };
        if let Some(lines) = data.total_lines.filter(|_| data.total_files > 0) {
            let _ = write!(size, ", {}", plural(lines, "line"));
        }
        let mut out = format!(
            "{} | {size}{}\n{}",
            header_path(&data.path),
            truncation_note(self.next_skip.is_some()),
            self.body
        );
        let mut hint = |label: &str, args: &[OsString]| {
            if let Some(command) = command_line(args) {
                let _ = writeln!(out, "{label}: {command}");
            }
        };
        if let Some(closed) = &self.closed {
            hint("one directory", &self.args(closed, &Overrides::default()));
        }
        if self.only_ignored {
            let all = Filter {
                no_ignore: true,
                ..self.filter
            };
            let label = "ignore rules left out some files; to list them, too";
            hint(label, &arguments(path, all));
        }
        if let Some(first) = data.unreadable.first() {
            let more = match data.unreadable.len() {
                1 => String::new(),
                count => format!(" and {} more", count - 1),
            };
            let _ = writeln!(out, "not read: {}{more}", path_on_one_line(first));
        }
        out
    }

    fn args(&self, path: &Path, limits: &Overrides) -> Vec<OsString> {
        let mut args = arguments(path, self.filter);
        push_limits(&mut args, limits);
        args
    }

    fn next(&self, path: &Path, limits: &Overrides) -> Option<Vec<OsString>> {
        let skip = self.next_skip?;
        let mut args = self.args(path, limits);
        args.extend(["--skip".into(), skip.to_string().into()]);
        Some(args)
    }

    pub fn to_envelope(&self, path: &Path, limits: &Overrides) -> Envelope<&OverviewData> {
        let envelope = Envelope::success("outline", &self.data);
        match self.next(path, limits) {
            Some(args) => envelope.truncated(json_args(&args)),
            None => envelope,
        }
    }
}

fn arguments(path: &Path, filter: Filter) -> Vec<OsString> {
    let mut args = outline_args(path);
    args.extend(filter.options().map(OsString::from));
    args
}
