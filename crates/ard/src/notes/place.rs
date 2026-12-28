use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::diff::vcs::normalized;
use crate::files::{real, with_slashes};
use crate::session::workspace;

pub fn repository(top: &Path) -> Option<PathBuf> {
    let git = top.join(".git");
    if git.is_dir() {
        return real(&git).ok();
    }
    if let Ok(link) = fs::read_to_string(&git) {
        let dir = top.join(link.strip_prefix("gitdir:")?.trim());
        return match fs::read_to_string(dir.join("commondir")) {
            Ok(common) => real(&dir.join(common.trim())).ok(),
            Err(_) => real(&dir).ok(),
        };
    }
    let jj = top.join(".jj/repo");
    let repo = match jj.is_dir() {
        true => jj,
        false => top.join(".jj").join(fs::read_to_string(&jj).ok()?.trim()),
    };
    let store = repo.join("store");
    match fs::read_to_string(store.join("git_target")) {
        Ok(target) => real(&store.join(target.trim())).ok(),
        Err(_) => real(&repo).ok(),
    }
}

pub fn top(dir: &Path) -> &Path {
    workspace(dir).unwrap_or(dir)
}

pub fn whole(path: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_default();
    let path = normalized(&cwd.join(path));
    let existing = path
        .ancestors()
        .find_map(|dir| Some((dir, real(dir).ok()?)));
    let Some((existing, whole)) = existing else {
        return path;
    };
    match path.strip_prefix(existing) {
        Ok(rest) if !rest.as_os_str().is_empty() => whole.join(rest),
        _ => whole,
    }
}

pub fn shown(root: &Path, path: &Path) -> PathBuf {
    let file = root.join(path);
    let cwd = whole(Path::new("."));
    if !cwd.starts_with(root) {
        return file.components().collect();
    }
    let shared = cwd.components().zip(file.components());
    let shared = shared.take_while(|(a, b)| a == b).count();
    let up = cwd.components().skip(shared).map(|_| Component::ParentDir);
    let relative: PathBuf = up.chain(file.components().skip(shared)).collect();
    with_slashes(&relative)
}
