# aho

Agent handover: shows where the work of this session stands, and keeps what would have to be found out again:
demands, decisions, what has failed, the next steps, and notes about code.

```sh
aho                                         # all of it, and what has changed, failed and runs right now
aho add next 'Rename it in docs, then test' # what is to be done
aho add rule 'No comments in code'          # what the user demands, in their words
aho add decision 'State is below HOME, as the temporary folder is emptied'
aho add failed 'A lock file per session: slow on Windows'
aho add note src/a.rs open_file '3 tries'   # about code: a symbol, a section, or lines as in src/a.rs:40-80
aho add decision 'The cache stays, tests pass' --run 12     # only if run 12 of ash has passed
aho add --replace 1 'Only the docs are left'
aho done 1                                  # a 'next' is done
aho notes                                   # all notes, and whether their code has changed
aho show n1                                 # what has changed in the code of a note
aho rm 2 n1                                 # what no longer counts
```

- An entry has a number, such as `4`, a note one with `n`, such as `n12`. A new one never takes the place of
  another: only `--replace` does.
- `aho` looks at files, runs and jobs when it is called. Write only what it does not find itself.
- What is in doubt comes first: an edit that was not written, or code that has changed since the run of `--run`.
- They belong to the session and outlive a compaction, `ash end` and a restart: they are kept for 30 days.

More about one command: `aho COMMAND --help`. Several entries at once, limits: `aho add --help`. Sessions, files, exit
codes: `aho skills rules`.

## Options

{{options}}
