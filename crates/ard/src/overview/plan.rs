use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};
use std::path::Path;

use super::tree::{Directory, File, Tree};
use crate::reader::{on_one_line, path_on_one_line, plural};

const MOST_FOR_ALL: (usize, usize) = (3, 4);
const MOST_FOR_SOME: (usize, usize) = (3, 5);
const LARGEST_PART: usize = 6;
const LINES_ROOM: usize = " 1234567".len();
const MAX_ALIKE: usize = 6;

#[derive(Debug)]
pub enum Item<'a> {
    Source(&'a File),
    Others(Others<'a>),
    Closed(&'a Directory),
}

#[derive(Debug, Default)]
pub struct Others<'a> {
    pub files: Vec<&'a File>,
    pub groups: Vec<(&'a str, usize)>,
}

#[derive(Debug)]
pub struct Entry<'a> {
    pub directory: &'a Directory,
    pub item: Item<'a>,
}

#[derive(Debug)]
pub struct Plan<'a> {
    pub entries: Vec<Entry<'a>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Candidate<'a> {
    is_primary: bool,
    has_sources: bool,
    depth: Reverse<usize>,
    sources: usize,
    path: Reverse<&'a Path>,
    index: usize,
}

impl<'a> Plan<'a> {
    pub fn new(tree: &'a Tree, budget: usize) -> Self {
        let part = |(count, of): (usize, usize)| budget / of * count;
        let root = &tree.root;
        let mut open = HashSet::new();
        if cost_of_all(root, part(MOST_FOR_ALL)).is_some() {
            open_all(root, &mut open);
        } else {
            open = choose(root, part(MOST_FOR_SOME));
        }
        let mut entries = Vec::new();
        push_entries(root, &open, &mut entries);
        if cost_of_listing(root) > budget {
            entries.sort_by_key(|entry| !matches!(entry.item, Item::Closed(_)));
        }
        Self { entries }
    }

    pub fn lists_all(&self) -> bool {
        self.entries.iter().all(|entry| match &entry.item {
            Item::Source(_) => true,
            Item::Others(others) => others.groups.is_empty(),
            Item::Closed(_) => false,
        })
    }

    pub fn page(&self, skip: usize, budget: usize) -> (&[Entry<'a>], usize) {
        let rest = &self.entries[skip.min(self.entries.len())..];
        let mut used = 0;
        let mut count = 0;
        let mut last = None;
        for entry in rest {
            let mut cost = entry.item.cost();
            let has_heading = !matches!(entry.item, Item::Closed(_));
            if has_heading && last != Some(&entry.directory.path) {
                cost += cost_of_heading(entry.directory);
                last = Some(&entry.directory.path);
            }
            if count > 0 && used + cost > budget {
                break;
            }
            used += cost;
            count += 1;
        }
        (&rest[..count], used)
    }
}

fn open_all<'a>(directory: &'a Directory, open: &mut HashSet<&'a Path>) {
    open.insert(&directory.path);
    for below in &directory.directories {
        open_all(below, open);
    }
}

fn choose(root: &Directory, room: usize) -> HashSet<&Path> {
    let mut largest = room / LARGEST_PART;
    let mut later = Vec::new();
    let mut open = HashSet::new();
    let mut known = vec![root];
    let mut used = cost_of_listing(root);
    let mut waiting = BinaryHeap::new();
    let mut next = Some((0, 0));
    while let Some((index, depth)) = next {
        let directory = known[index];
        open.insert(directory.path.as_path());
        for below in &directory.directories {
            waiting.push(Candidate {
                is_primary: !below.is_secondary,
                has_sources: below.sources > 0,
                depth: Reverse(depth + 1),
                sources: below.sources,
                path: Reverse(&below.path),
                index: known.len(),
            });
            known.push(below);
        }
        next = None;
        loop {
            let Some(candidate) = waiting.pop() else {
                waiting.extend(later.drain(..));
                largest = room;
                if waiting.is_empty() {
                    break;
                }
                continue;
            };
            let directory = known[candidate.index];
            let listing = cost_of_listing(directory);
            let cost = used + listing - Item::Closed(directory).cost();
            if cost > room {
                continue;
            }
            if listing > largest {
                later.push(candidate);
            } else {
                used = cost;
                next = Some((candidate.index, candidate.depth.0));
                break;
            }
        }
    }
    open
}

fn push_entries<'a>(directory: &'a Directory, open: &HashSet<&Path>, entries: &mut Vec<Entry<'a>>) {
    entries.extend(items_of(directory).map(|item| Entry { directory, item }));
    for below in &directory.directories {
        if open.contains(below.path.as_path()) {
            push_entries(below, open, entries);
        } else {
            let item = Item::Closed(below);
            entries.push(Entry {
                directory: below,
                item,
            });
        }
    }
}

fn items_of(directory: &Directory) -> impl Iterator<Item = Item<'_>> {
    let mut alike: BTreeMap<&str, Vec<&File>> = BTreeMap::new();
    for file in directory.files.iter().filter(|file| !file.is_code()) {
        alike.entry(file.extension()).or_default().push(file);
    }
    let mut others = Others::default();
    let mut documents = Vec::new();
    for (extension, files) in alike {
        if files.len() > MAX_ALIKE {
            others.groups.push((extension, files.len()));
        } else if files.iter().all(|file| file.language.is_some()) {
            documents.extend(files.iter().map(|file| &file.path));
        } else {
            others.files.extend(files);
        }
    }
    let has_line = move |file: &&File| file.is_code() || documents.contains(&&file.path);
    let sources = directory.files.iter().filter(has_line);
    others.files.sort_by_key(|file| &file.path);
    let has_others = !others.files.is_empty() || !others.groups.is_empty();
    let others = has_others.then_some(Item::Others(others));
    sources.map(Item::Source).chain(others)
}

impl Item<'_> {
    fn cost(&self) -> usize {
        let file = |file: &File| name_of(file).chars().count() + LINES_ROOM;
        1 + match self {
            Self::Source(source) => file(source),
            Self::Others(others) => {
                let files = others.files.iter().map(|other| {
                    let link = other.link.as_ref();
                    file(other) + link.map_or(0, |link| 4 + link.as_os_str().len())
                });
                let groups = others.groups.iter();
                let groups = groups.map(|(extension, _)| extension.len() + LINES_ROOM + 6);
                let parts = others.files.len() + others.groups.len();
                OTHERS.len() + files.chain(groups).sum::<usize>() + 2 * parts
            }
            Self::Closed(directory) => closed_line(directory).chars().count(),
        }
    }
}

pub const OTHERS: &str = "others: ";

pub fn name_of(file: &File) -> String {
    let name = file.path.file_name().unwrap_or(file.path.as_os_str());
    on_one_line(&name.to_string_lossy())
}

pub fn heading(directory: &Directory) -> String {
    format!("{}:", directory_name(directory))
}

fn directory_name(directory: &Directory) -> String {
    let path = path_on_one_line(&directory.path.to_string_lossy());
    path + std::path::MAIN_SEPARATOR_STR
}

pub fn closed_line(directory: &Directory) -> String {
    let name = directory_name(directory);
    let total = directory.total;
    let types = directory.main_types();
    if let [(extension, count)] = types[..]
        && count == total
    {
        return format!("{name} {}", plural(total, &format!("{extension} file")));
    }
    let types: Vec<String> = types
        .iter()
        .map(|(extension, count)| format!("{count} {extension}"))
        .collect();
    let types = match &types[..] {
        [] => String::new(),
        types => format!(" ({})", types.join(", ")),
    };
    format!("{name} {}{types}", plural(total, "file"))
}

fn cost_of_heading(directory: &Directory) -> usize {
    heading(directory).chars().count() + 1
}

fn cost_of_listing(directory: &Directory) -> usize {
    let mut files = items_of(directory).map(|item| item.cost()).peekable();
    let heading = if files.peek().is_some() {
        cost_of_heading(directory)
    } else {
        0
    };
    let below = directory.directories.iter();
    let below = below.map(|below| Item::Closed(below).cost());
    heading + files.chain(below).sum::<usize>()
}

fn cost_of_all(directory: &Directory, limit: usize) -> Option<usize> {
    if directory.total > limit {
        return None;
    }
    let files: usize = items_of(directory).map(|item| item.cost()).sum();
    let heading = cost_of_heading(directory).min(files);
    let mut cost = files + heading;
    for below in &directory.directories {
        cost += cost_of_all(below, limit)?;
    }
    (cost <= limit).then_some(cost)
}
