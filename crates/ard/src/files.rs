use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use ignore::WalkBuilder;

pub(crate) const MAX_THREADS: usize = 12;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    pub no_ignore: bool,
    pub hidden: bool,
}

impl Filter {
    pub(crate) fn options(self) -> impl Iterator<Item = &'static str> {
        let ignored = self.no_ignore.then_some("--no-ignore");
        ignored.into_iter().chain(self.hidden.then_some("--hidden"))
    }
}

pub(crate) fn walk(root: &Path, filter: Filter) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .standard_filters(!filter.no_ignore)
        .hidden(!filter.hidden)
        .require_git(false);
    if !filter.no_ignore {
        builder.filter_entry(|entry| entry.file_name() != ".git");
    }
    builder
}

pub(crate) fn shown_path(path: &Path) -> &Path {
    path.strip_prefix(".").unwrap_or(path)
}

pub(crate) fn real(path: &Path) -> io::Result<PathBuf> {
    let real = path.canonicalize()?;
    Ok(
        match real.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
            Some(plain) if cfg!(windows) && !plain.starts_with("UNC") => plain.into(),
            _ => real,
        },
    )
}

pub(crate) fn with_slashes(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) if cfg!(windows) && !text.starts_with(r"\\") => text.replace('\\', "/").into(),
        _ => path.to_owned(),
    }
}

pub(crate) fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let threads = threads.min(MAX_THREADS).min(items.len());
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results = thread::scope(|scope| {
        let worker = || {
            let mut done = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(index) else {
                    return done;
                };
                done.push((index, work(item)));
            }
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(worker)).collect();
        let results = workers.into_iter().flat_map(|one| match one.join() {
            Ok(done) => done,
            Err(panic) => std::panic::resume_unwind(panic),
        });
        results.collect::<Vec<_>>()
    });
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_results_keep_the_order_of_the_items() {
        for count in [0, 1, 8, 9, 1000] {
            let items: Vec<usize> = (0..count).collect();
            let doubled: Vec<usize> = items.iter().map(|n| n * 2).collect();
            assert_eq!(in_parallel(&items, |n| n * 2), doubled);
        }
    }
}
