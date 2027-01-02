# aed retry

When `aed apply` or `aed replace` fails, nothing is written, and the edits are kept. It prints the command to
run, with an ID. Give only the edits that did not fit, and of them only what is different:

```sh
aed retry ID src/a.rs src/b.rs <<'AED'
@@ edit 2
@@ replace
the right old text
AED
```

- `@@ edit 2` and an edit below it take the place of edit 2. What you leave out stays: here
  the new text, and a place such as `in Reader::open`. `in *` takes that away.
- `@@ with` alone, below `@@ edit 2`, gives another new text.
- An edit of one line, such as `@@ move NAME after OTHER`, is given as a whole.
- Lines that you add around the old text, to make it the only one of its kind, stay in the
  file, around the new text as well. If a line could be lost, the message asks for the new text
  again.
- `@@ drop 2` leaves edit 2 out. `@@ edit 3` adds one if there was no edit 3. If all are dropped, they are given up:
  nothing is written, and the ID is gone.
- If only one edit did not fit, `@@ edit` can be left out.
- Name all files, also those of the edits that were right. The printed command has them, also
  those that the failed one had left out. If some are outside of the current directory, it has
  `--root` with the directory to allow.
- To run the same edits again, such as with one more file on the command line, give no input:
  `aed retry ID src/a.rs </dev/null`. If input stays open without any text, it gives up after 10
  seconds.
- Run it in the same directory as the failed command, with the options that it prints.
- If a name such as `@lib` stands for another directory by now, nothing is changed.

All edits are matched against the files as they are now, and still all or none are made. If
it fails again, the ID stays the same, and what you have corrected is kept.

Edits are kept for 7 days, or until they are made. The ID belongs to one command, so several
agents in one directory do not disturb each other. While they are kept, a note of `aho` about one
of the files says that the edit was not written: `aho skills rules`.

Nothing is kept by `aed diff`, `aed write` and `aed rename`, after exit code 6, if the input has a
mistake that belongs to no edit, or if an edit names a protected file; and by `aed replace` if a
file is outside of the current directory. Then no `aed retry` command is printed: give the whole
command again.

## Arguments and options

{{options}}
