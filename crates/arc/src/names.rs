use std::path::Path;

use crate::bound;
use crate::config::check_name;
use crate::files;
use crate::model::Error;
use crate::request::{Context, Job, Lines};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobName {
    pub node: String,
    pub job: Job,
}

impl JobName {
    pub fn parse(text: &str) -> Result<Self, String> {
        let odd = || {
            format!(
                "'{text}' names no job; write the node and the number, such as linux#12, or the \
                 name, such as linux:api-srv"
            )
        };
        let (node, job) = text.split_once(['#', ':']).ok_or_else(odd)?;
        check_name(node)?;
        let job = match job.parse() {
            Ok(number) => Job::Number(number),
            Err(_) if text[node.len()..].starts_with(':') && ash::session::is_name(job) => {
                Job::Name(job.to_owned())
            }
            Err(_) => return Err(odd()),
        };
        Ok(Self {
            node: node.to_owned(),
            job,
        })
    }

    pub fn shown(&self) -> String {
        let node = &self.node;
        match &self.job {
            Job::Number(number) => format!("{node}#{number}"),
            Job::Name(name) => format!("{node}:{name}"),
            Job::Request(request) => format!("{node} --request {request}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogName {
    pub job: JobName,
    pub lines: Option<Lines>,
}

impl LogName {
    pub fn parse(text: &str) -> Result<Self, String> {
        let start = text.find(['#', ':']).map_or(text.len(), |at| at + 1);
        let (job, lines) = match text[start..].split_once(':') {
            Some((job, lines)) => (&text[..start + job.len()], Some(lines)),
            None => (text, None),
        };
        let lines = lines.map(|lines| {
            range(lines).ok_or_else(|| format!("'{lines}' is no range of lines, such as 22-240"))
        });
        Ok(Self {
            job: JobName::parse(job)?,
            lines: lines.transpose()?,
        })
    }
}

fn range(lines: &str) -> Option<Lines> {
    let (start, end) = lines.split_once('-').unwrap_or((lines, lines));
    let start: usize = start.parse().ok()?;
    let end = match end {
        "" => None,
        end => Some(end.parse().ok()?),
    };
    let is_range = start > 0 && end.is_none_or(|end| start <= end);
    is_range.then_some(Lines::Range(start, end))
}

pub fn new_job(text: &str) -> Result<(String, String), String> {
    match JobName::parse(text) {
        Ok(JobName {
            node,
            job: Job::Name(name),
        }) => Ok((node, name)),
        _ => Err(format!(
            "'{text}' is no name for a new job; write the node and a name of lowercase letters, \
             digits, '-' and '_', such as linux:api-srv"
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePath {
    pub node: String,
    pub path: String,
}

impl RemotePath {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (node, path) = text.split_once(':').ok_or_else(|| {
            format!("'{text}' names no path on a node; write it such as linux:work/api")
        })?;
        check_name(node)?;
        if path.is_empty() {
            return Err(format!(
                "'{text}' has no path; for the workdir of the node, write {node}:."
            ));
        }
        Ok(Self {
            node: node.to_owned(),
            path: path.to_owned(),
        })
    }
}

const OWN: &str = "arc";
const MAX_NAME: usize = 40;

pub fn name_of(path: &str) -> Option<(&str, &str)> {
    let (first, rest) = path.split_at(path.find('/').unwrap_or(path.len()));
    let is_name = first == "@" || bound::name_in(first).is_some();
    is_name.then_some((first, rest))
}

pub fn own_place(dir: &Path, client: &str) -> String {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let name = name.chars().take(MAX_NAME);
    let name: String = name.map(|c| if is_allowed(c) { c } else { '_' }).collect();
    let mut sum = blake3::Hasher::new();
    sum.update(client.as_bytes()).update(&[0]);
    sum.update(dir.as_os_str().as_encoded_bytes());
    let sum = sum.finalize().to_hex();
    format!("{OWN}/{name}-{}", &sum[..8])
}

pub fn check_are_free(context: &Context) -> Result<(), Error> {
    if context.names.is_empty() {
        return Ok(());
    }
    let home = files::home()?;
    let workdir = files::expand(context.workdir.as_ref(), &home, &home);
    let is_there = |name: &&String| workdir.join(name).symlink_metadata().is_ok();
    match context.names.iter().find(is_there) {
        None => Ok(()),
        Some(name) => Err(Error::usage(format!(
            "'{name}' stands for a directory that arc picks, and there is something called that \
             in {}, too\nfor the latter: ./{name}\nfor the former: give that one another name",
            workdir.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_has_a_node() {
        let job = |text: &str| JobName::parse(text).map(|job| (job.node, job.job));
        let expected = |job| Ok(("linux".to_owned(), job));
        assert_eq!(job("linux#12"), expected(Job::Number(12)));
        assert_eq!(job("linux:12"), expected(Job::Number(12)));
        assert_eq!(job("linux:api-1"), expected(Job::Name("api-1".to_owned())));
        for odd in [
            "12",
            "linux",
            "linux#",
            "linux#api",
            "linux:A",
            "#12",
            "Linux#1",
            "a:b#1",
        ] {
            assert!(job(odd).is_err(), "{odd}");
        }
        assert!(new_job("linux:12").is_err());
        assert!(new_job("linux:api").is_ok());
    }

    #[test]
    fn a_log_can_have_lines() {
        let lines = |text: &str| LogName::parse(text).map(|log| log.lines);
        assert_eq!(lines("a#12"), Ok(None));
        assert_eq!(lines("a#12:22-240"), Ok(Some(Lines::Range(22, Some(240)))));
        assert_eq!(lines("a:api:5"), Ok(Some(Lines::Range(5, Some(5)))));
        assert_eq!(lines("a:12:5-"), Ok(Some(Lines::Range(5, None))));
        for odd in ["a#12:", "a#12:0-3", "a#12:9-3", "a#12:x", "a:api:-5"] {
            assert!(lines(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn a_path_can_start_with_a_name() {
        assert_eq!(name_of("@"), Some(("@", "")));
        assert_eq!(name_of("@/a/b"), Some(("@", "/a/b")));
        assert_eq!(name_of("@web"), Some(("@web", "")));
        assert_eq!(name_of("@web/a"), Some(("@web", "/a")));
        for path in [
            "", ".", "a/@web", "./@web", "~/@web", "/@", "@Web", "@12", "@all", "@a.b",
        ] {
            assert_eq!(name_of(path), None, "{path}");
        }
    }

    #[test]
    fn each_directory_has_a_place_of_its_own() {
        let of = |dir: &str, client: &str| own_place(Path::new(dir), client);
        let first = of("/a/web", "x");
        assert!(
            first.starts_with("arc/web-") && first.len() == 16,
            "{first}"
        );
        assert_eq!(first, of("/a/web", "x"));
        assert_ne!(first, of("/b/web", "x"));
        assert_ne!(first, of("/a/web", "y"));
        assert!(of("/a/my wéb", "x").starts_with("arc/my_w_b-"));
        assert!(of("/", "x").starts_with("arc/-"));
    }

    #[test]
    fn a_path_has_a_node() {
        assert_eq!(RemotePath::parse("a:~/x:y").unwrap().path, "~/x:y");
        for odd in ["a", "a:", "/x", "./a:b"] {
            assert!(RemotePath::parse(odd).is_err(), "{odd}");
        }
    }
}
