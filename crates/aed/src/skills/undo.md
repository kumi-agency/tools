---
name: aed-undo
description: Takes back a change that aed apply, aed replace or aed retry has made, byte by byte, with aed undo and the ID that the change has printed. Use it when a change was wrong, instead of editing the files back or using git checkout, which would lose other work.
---

# aed undo

Every change prints an ID at the end of its first line, as in `(undo: k3f9m)`.

```sh
aed undo ID src/a.rs src/b.rs
```

- Name all files of the change. If one is missing, the message has the whole command.
- If it needs options as well, such as `--root`, the change ends with `to undo:` and the whole
  command.
- Files that the change has made are removed.
- If a file was changed since, by whomever, nothing is undone. If that was `aed`, the message has
  the command that takes the later change back first.
- Without an ID that is known, the last changes of the files are listed:
  `aed undo src/a.rs`.
- An undo prints an ID as well, and can be taken back itself.
- Changes are kept for 7 days.
- If a name such as `@lib` stands for another directory by now, nothing is undone,
  and the message has the command with whole paths.

## What is kept

The replaced parts of files, edits that did not fit and long diffs are kept for 7 days in the
directory for temporary files, where only you can read them. If it cannot be used, `aed` works
all the same, with a warning, but then the change cannot be undone.

## How files are written

- Each file is replaced in a single step, so none is ever half written. If a step fails, those
  before it are taken back.
- Permissions, owner, access list and attributes stay. If one cannot be kept, nothing is
  written.
- A symbolic link stays, and the file it leads to is changed. If a file has several names (hard
  links), only the one given leads to the new content, and the output says so.
- Several `aed` can change one file at the same time. They wait for each other, up to 10 seconds.
- A change by another program is noticed, with exit code 4, unless it comes in the last moment
  before the file is replaced. Then it is lost.
- Only if `aed` is killed while it replaces several files can some be new and others old. The
  old ones are then next to them as `.aed-...-NAME.bak`, and the next run for a file in that
  directory names them. With exit code 6, the output names each file and its backup.

## Arguments and options

{{options}}
