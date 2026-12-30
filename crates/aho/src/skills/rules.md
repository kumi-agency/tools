# aho: what holds for all commands

## What `aho` prints

```text
[aho] where the work stands, read just now; it wins over anything older
written 12m ago, before the last 3 runs; changed since: src/a.rs
rule
  2 No comments in code
next
  4 Rename the alias in docs, then test
decision
  3 State is below HOME, as the temporary folder is emptied
changed in /repo/api: 2 files, +30 -12
  src/a.rs +10 -2
  src/b.rs +20 -10
last check: #14 api exit=101 cargo test, 3m ago: test result: FAILED. 40 passed; 2 failed; failed: reads_a, reads_b (ash log 14); OUT OF DATE, changed since: src/a.rs
job: srv #13 running 4m02s: npm run dev
names: @web /repo/web
done: 1 Move the alias
1 note about code that has changed: aho notes
note n3 src/a.rs:51 open_file: retries only here, 3 times at most
```

- `written` is when an entry was last added, replaced, done or deleted. Runs and changed files after that may be
  missing in the entries.
- `changed` is what `ard diff --stat` finds in the workspace of the current directory, in those with a name and in
  those where something has run in this session. Outside of a workspace, those directly below count, too.
- `last check` is the last build or test of each directory. `OUT OF DATE` lists changed files that are newer than
  its end, so its result says nothing about them.
- Paths below a directory with a name begin with it, as in `changed in @web:` and `note n3 @web/src/a.rs`.
- `note` is a note whose code is still the same. The others are only counted.
- If the session of `ash` has expired, it says which jobs were stopped and which names are gone.
- If this session has no entries, but another one about the same place has, it names the command that shows them.
- It has at most 6000 characters, or those of `--max-chars`. Notes are left out first, entries never.
- Nothing is asked of other machines: `arc status` shows what runs there.
- Checks, jobs and names come from `ash`. Neither `ash` nor `ard` has to be installed for the rest.

## Sessions

- The session is that of `ash`: `--session`, else the variable ASH_SESSION, else the session of Claude Code, else the
  repository, else the directory. In JSON, `session_source` says which it was: `option`, `env`, `claude`, `repo` or
  `cwd`.
- A compaction and resuming keep the session of Claude Code. `/clear` and a fork start another one.

## Files

- Entries are in `~/.local/state/aho`, or in `aho` below XDG_STATE_HOME, or in AHO_STATE_DIR, a whole path; on Windows,
  in `aho` below LOCALAPPDATA. They are kept for 30 days after the session has last written one.
- Notes are where `ard note` had them, so those from before are still there: in `~/.local/state/ard/notes`, or in
  `ard/notes` below XDG_STATE_HOME, or in `notes` below ARD_STATE_DIR; on Windows, in `ard/notes` below LOCALAPPDATA.
  Each is kept for 30 days after it was last written.
- Only you can read them. Nothing is written to the repository or sent anywhere.

{{together}}

## Output

- `--json` prints one object: `ok`, `command`, `data`, `truncated`, `next`, `error`.
- `@NAME/a.rs` is a path in a directory that `ash bind` or `ard bind` has named, and `aho @NAME` or `aho -C DIR` works
  there, in the same session.
- Exit codes: 0; 1 if there is no such entry, note or symbol; 2 for a wrong call or a file that cannot be read; 3 if
  several symbols have the name.
