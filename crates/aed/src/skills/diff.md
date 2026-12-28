---
name: aed-diff
description: Shows with aed diff what aed apply would change, as a diff, without writing anything. Use it before a change that is large or hard to judge, or when someone wants to see a change first. It also explains the output of the other commands, as text and as JSON.
---

# aed diff

```sh
aed diff src/a.rs <<'AED'
@@ replace
let limit = 200;
@@ with
let limit = 100;
AED
```

It takes the same input as `aed apply`, checks it in the same way and has the same exit
codes: see `aed skills apply`. Nothing is written, and nothing is kept for `aed retry` or
`aed undo`.

For most changes, `aed apply` itself is enough. It shows the changed lines as well, writes
nothing unless all edits fit, and can be taken back with `aed undo`.

## Output of all commands

- Of more than 8 added or removed lines in one place, the first 4 and the last 2 are shown. If
  anything is left out, also because of `--max-chars`, `full diff:` names a file with the whole
  change. It is a patch that `git apply` can use, also in reverse. Only you can read it, and it
  is removed after 7 days.
- If a text is not found, `closest:` names the most similar place. It is only a hint: `aed`
  never changes text that is merely similar.
- If a path starts with a name, the output says once which directory that is.
- Problems go to standard error, all else to standard output. If there are several problems,
  the exit code is that of the most serious one, in the order 6, 5, 4, 2, 3, 1.

After a change, a file is checked for syntax errors that it did not have before, if it is JSON,
XML or in a language that `aed skills apply` lists, and not over 1 MB. They are only a warning,
and the exit code stays 0. The error can be noticed far below its cause, and the newest syntax of
a language may not be known. It is no compiler: wrong indentation in Python is not noticed.

## JSON

With `--json`, success and failure both print one object on standard output:

- `schema`: number of the layout. Within one number, fields are only added.
- `ok`, `command`, `truncated`: the last says that a diff was cut.
- `error`: `code` and `message` of the most serious problem, else null. Codes are usage,
  not_found, count, ambiguous, overlap, undeclared_file, protected, outside_root, encoding,
  binary, io, changed, rolled_back and partial.
- `data.added`, `data.removed`: numbers of lines.
- `data.files`: each with `path`, `resolved_path`, `status` (created, modified, deleted,
  unchanged), `outcome` (written, planned, untouched, restored, restore_failed), `added`,
  `removed`, `encoding`, `line_ending`, `diff`, `diff_truncated` and `backup`.
- `data.edits`: each with `index`, `input_line`, `op`, `expected`, `total_hits`,
  `indentation_adjusted` and `hits`, the first 20 matches with `path`, `start`, `end`,
  `new_start`, `new_end` and `symbol`. A move has `moved`, with the new place and what it may
  leave to do, and its hits have `new_path` if they went to another file.
- `data.problems`: each with `edit`, `input_line`, `path`, `code`, `message` and, if known,
  `nearest`, `candidates` and `excerpt`, what the file has there.
- `data.undo`, `data.retry`: the commands to run next, as lists of arguments, or null.
- `data.syntax_errors`: what the change has broken. `data.warnings`: all warnings as text.
- `data.diff_file`: the file with the whole diff, if one was cut.

`command` and `data` are null if the arguments are wrong. `aed skills COMMAND --json` has its
text in `data.text`.

## Permissions of an agent

All files that can change are in the first line of a command, also for `retry` and `undo`. In
Claude Code, the rule `Bash(aed diff *)` allows previews, and `Bash(aed apply *)`,
`Bash(aed replace *)`, `Bash(aed retry *)` and `Bash(aed undo *)` allow changes, also in
directories with a name or given by `--root`. A rule that denies `Edit` for a file does not hold
for `aed`. Add a `Bash` rule or a hook for that.

## Arguments and options

{{options}}
