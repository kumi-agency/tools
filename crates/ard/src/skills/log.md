---
name: ard-log
description: Lists the commits of a git or jj repository, or only those that changed a file, a directory or the lines of one function, with ard log. Use it instead of git log or jj log to find out when and why something changed, or which commit to look at.
---

# ard log

```sh
ard log                             # the last 20 commits
ard log src/a.rs                    # those that changed a file, also under older names
ard log src/a.rs open_file          # those that changed one function or type
ard log v1.0..v1.1 src              # of a range, those that changed a directory
ard log --full -n 1 HEAD            # author and whole message of one commit
```

Newest first, each with its short name, date and subject. The names can be used in other
commands: `ard diff 1a2b3c4^ 1a2b3c4` shows what a commit changed, and
`ard read 1a2b3c4:src/a.rs` the file as it was then.

- Above `renamed from`, and for that commit, use the new name of the file, and the old one below.
- A file that was deleted has a log, too, which shows the commit it went in.
- `added`, `deleted` and `renamed from` are about the file, also in the log of a function. The
  lines of a function are followed from where it is in the last commit looked at.
- In a shallow clone, the oldest commit seems to have added everything, which the output says. In
  a partial clone, git fetches what is missing.
- In jj, use `-r` for revisions, as in `jj log`. In a repository of both, git answers unless
  `-r` is given. Each line has the change and the commit, as in `qpvuntsm 1a2b3c4d5e6f
  2026-01-31 Add a thing`, whoever answers. With `-r`, `@` is the change of the working copy. A
  change that stands for several commits is left out, as is one that jj has not seen yet, and
  `not recorded yet` takes the place of the commit where files have changed since jj last
  looked. Without jj installed, there are only the names of commits.
- jj has to be 0.41 or newer. No file, operation or commit of it is changed by this. After a
  commit made with git, `ard log -r` asks you to run `jj status` first. `--ignore-working-copy`,
  as in `jj log`, works without that: it does not look at the files and writes nothing at all.
- In git, changes that are not committed do not appear. `ard diff` shows them.
- A file or directory of another repository, given by its path or as `@NAME`, has the log of
  that one: `ard log ../web/src/a.rs`.
- Authors are only in `--full` and JSON. Their addresses are never printed, also not in lines
  such as `Signed-off-by:`.
- Settings of git such as `log.showSignature` have no effect.
- In JSON, each of `commits` has `name`, `commit` (whole), `change` (of jj, or `null`), `date`,
  `author`, `subject`, and `message` with `--full`.

## Arguments and options

{{options}}
