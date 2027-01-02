# aho add

```sh
aho add next 'Rename the alias in docs, then test'
aho add rule 'No comments in code'
aho add decision 'State is below HOME, as the temporary folder is emptied'
aho add failed 'A lock file per session: slow on Windows'
aho add note src/a.rs open_file 'retries only here, 3 times at most'
aho add note src/a.rs:40-80 'holds the lock all the way'
aho add note README.md Installing 'needs no configuration'
aho add note src/a.rs 'the only place that opens files'   # the whole file
aho add decision 'The cache stays, tests pass' --run 12   # as run 12 of ash has shown
aho add --replace 1 'Only the docs are left'          # keeps its number and its kind
aho add --replace n1 '5 times at most'                # the same place, as it is now
```

Several at once. If one is wrong, none is written:

```bash
aho add - <<'AHO'
rule: no comments in code
decision: state is below HOME,
  as the temporary folder is emptied
next: rename the alias in docs
{"path": "src/a.rs", "symbol": "open_file", "text": "returns an error if the file is missing"}
{"path": "src/a.rs", "start": 40, "end": 80, "text": "the only place that takes the lock"}
{"replace": "1", "text": "Only the docs are left"}
{"kind": "decision", "text": "The cache stays, tests pass", "run": 12}
AHO
```

## Kinds

- `rule`: what the user demands or has corrected, in their words.
- `decision`: what was decided, and why.
- `failed`: what was tried and does not work, and why.
- `next`: a step to take. `aho done` marks it.
- `note`: a conclusion about a part of a file, which `aho` compares with the file from then on: `aho notes --help`.

## Entries

- A text has up to 2000 characters, and all that still count up to 4000 together. More is an error, and nothing is
  lost.
- `-` in the place of the text reads it from standard input: `aho add next -`. With `aho add -`, a line that starts
  with a space goes on with the text of the one before.
- `aho add --replace 4 decision TEXT` changes the kind, too. A step that was done is open again.
- They are kept as they are. Leave out keys and passwords.

## What it rests on

- `--run 12` says which run of `ash` shows it, for `decision`, `note` and `failed`. If that run has failed, or its tests
  have although the exit code is 0, nothing is noted and the exit code is 1; only `failed` takes such a run. Nor is it
  noted if the run has not ended yet, or if there is no such run in the session.
- From then on, `aho` tells if the code is another one than in run 12: `aho skills rules`.
- A note about a file with an edit that `aed` could not write says so at once:
  `noted n5 | a.py:1 variable x | an edit of a.py was not written (aed retry k3f9m)`.
- Whether a text is true, no tool can tell.

## Notes

- A note has up to 300 characters. It is about a symbol, a section, a part of a data file, lines, or the whole file.
  Write what is not plain from the code: limits, reasons, what must not be done.
- One about the whole file is not outdated when the file changes, only when it is gone.
- A second note about the same place is added to the first.
- Changes that were never committed count as well: notes compare the text itself, of which they keep a copy.
- Files for secrets, told by their names, such as `.env`, `id_rsa` or `*.pem`, are refused.
- In JSON, `line` tells apart symbols with the same name, as `--line` does.

## Arguments and options

{{options}}
