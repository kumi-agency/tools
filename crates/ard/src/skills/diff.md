# ard diff

```sh
ard diff                            # everything since the last commit
ard diff src/a.rs                   # one file; a directory works, too
ard diff src/a.rs open_file         # inside one function or type
ard diff src/a.rs --stat            # every function that changed in the file
ard diff --staged                   # only what is staged
ard diff HEAD~1 HEAD                # what the last commit changed
ard diff v1.0..v1.1 src             # between two releases, in a directory
```

Without revisions, that is every change since the last commit: staged, not staged, and new
files that are not tracked yet. A change that fits the budget is printed whole. Of a larger
one, each file gets one line with the functions and types that changed: `+` marks new ones,
`-` those that are gone. Then ask for one file, or one function or type in it. The sums of
such an overview leave out untracked files. An untracked file over 10 MB is not read.

## Renamed names

If a name was replaced by another one everywhere in a file, and nothing else in a line, the line is
left out as soon as there are three such lines, and one line at the top counts them for each file:

```text
renamed open_file to open_path, 24 lines left out: src/a.rs 21, src/b.rs 3
```

A file in which nothing else changed is not listed any more. `--full` shows all lines, and so do
`--json`, which has a list `renames` as well, and the diff of a single file. Lines are not left out if
the old name is still in the file, if the new name was there before, or in changes of more than 400
files or 20,000 lines.

## Revisions

- In git, they come first, as in `git diff`: `A`, `A B`, `A..B` or `A...B`. They can be
  kept apart from the file with `--`, as in `ard diff -- docs`. A name that is both a revision
  and a file is an error without it.
- In jj, use `-r`, `--from` and `--to`, as in `jj diff`.
- In a repository of both, either form works. Without revisions, git answers, or jj if the
  working copy is a merge or its parent has a conflict.
- jj has to be 0.41 or newer. After a commit made with git, `ard diff -r` asks you to run
  `jj status` once, or to add `--ignore-working-copy`.
- `--ignore-working-copy` does not look at the files and takes the working copy as jj last
  recorded it. In a repository of both, it asks jj. It is an error in one of git alone, and with
  a single revision of git, which is compared with the files.
- They are those of the repository that holds the file or directory. `ard diff ../web` shows
  all changes in another one, and `@NAME` works, too. Only for a submodule itself, the outer
  one answers; `ard -C DIR diff` goes inside.

## Output

`+` and `-` follow the number of an added or removed line. Removed lines have their number
in the old file, all others in the new one. `@@` starts a new place and names the function
it is in.

- A renamed file is found by either name, and a deleted function or a section of Markdown by
  its name. The parts of long functions are not listed, but found by name, as in `ard symbol`.
- After the counts stand a new mode, symbolic links, submodules, conflicts and changed line
  breaks. `␍` marks a carriage return where only some of the changed lines have one.
- A changed line over the line limit is shown from shortly before the first difference. `next:`
  reads it from its start.
- `partial` means that a version has syntax errors, so symbols may be missing.
- Data files such as JSON and YAML are compared as text, without names.
- Renames, line endings, filters and binary files go by the rules of git or jj. Settings such as
  `diff.external` or `diff.noprefix` have no effect.
- In JSON, each of `files` has `path`, `old_path`, `status`, `added`, `removed`, and `hunks` or
  `symbols`.

Nothing that you can see is changed in the repository. jj stores a snapshot of the files as
unused objects, until `jj util gc`; not with `--ignore-working-copy`. The output is no patch:
to apply or save a change, use `git diff` itself.

## Arguments and options

{{options}}
