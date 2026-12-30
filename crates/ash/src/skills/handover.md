# ash handover

```sh
ash handover                                     # where the work stands
ash handover 'Rename the alias in docs, then test'    # keep what comes next
```

```text
[ash] where the work stands, read just now; it wins over anything older
next, as you wrote 12m ago, before the last 3 runs: Rename the alias in docs, then test
changed in /repo/api: 2 files, +30 -12
  src/a.rs +10 -2
  src/b.rs +20 -10
last check: #14 api exit=101 cargo test, 3m ago: test result: FAILED. 40 passed; 2 failed; failed: reads_a, reads_b (ash log 14); OUT OF DATE, changed since: src/a.rs
job: srv #13 running 4m02s: npm run dev
names: @web /repo/web
1 note about code that has changed: ard note list
note src/a.rs:51 open_file: retries only here, 3 times at most
```

- A text replaces the one before, with at most 2000 characters. An empty one, `''`, removes it, and `-` reads
  it from standard input. Write what no file shows: the next step, why, and what has failed. Add it to a
  command that you call anyway: `ash again && ash handover 'Now the docs'`.
- `changed` is what `ard diff --stat` finds in the workspace of the current directory, in those with a name and in
  those where something has run in this session. Outside of a workspace, those directly below count, too.
- `last check` is the last build or test of each directory. `OUT OF DATE` lists changed files that are newer than
  its end, so its result says nothing about them.
- Paths below a directory with a name begin with it, as in `changed in @web:` and `note @web/src/a.rs`.
- `note` is what `ard note add` has kept in this session, if its code is still the same. The others are only
  counted.
- It has at most 6000 characters, or those of `--max-chars`. Notes come last and are left out first.
- Nothing is asked of other machines: `arc status` shows what runs there.
- `ash end` removes the text.

## By itself, with Claude Code

In `~/.claude/settings.json`:

```json
{
  "hooks": {
    "SessionStart": [
      {"matcher": "compact|resume", "hooks": [{"type": "command", "command": "ash handover --hook"}]}
    ]
  }
}
```

After a compaction, or when the session is resumed, the handover is added to the context. The session is that of
the hook, unless `ASH_SESSION` is set. For every other hook, nothing is printed. For other programs, there is
`ash handover --json`.

It does not replace the summary of a compaction: one that keeps the code of the next step saves reading it again.

## Arguments and options

{{options}}
