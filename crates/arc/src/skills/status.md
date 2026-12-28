---
name: arc-status
description: Shows which of the known machines answer, how long that takes, and which jobs run there, with arc status. Use it to find the number of a job that was started earlier, to see whether something still runs, or before you use a shared machine.
---

# arc status

```sh
arc status                      # every node
arc status linux                # this one
arc status linux#12             # everything about one job
arc status linux --all-sessions
```

```text
[linux] online (12ms) linux,x86_64
  jobs:   #12 running 1m40s cargo build
          api-srv #9 running 3d npm run dev
  recent: #11 exit=0 (3.2s) cargo test
  others: 2 running in other sessions
[gpu] unreachable: connection timed out
```

- `jobs` are those of this session that run, and `recent` are the last 5 that have ended, the latest
  first. `--all-sessions` also shows those of others, and whose they are.
- `arc status linux#12` has the whole command, the directory, the number of the process, and for how long
  it has printed nothing.
- A node that does not answer within 5 seconds is `unreachable`. The others are shown all the same, and
  the exit code is 125.

A job belongs to the session that has started it. Others can read it, but need `arc stop --force` to end it.
The session is that of `--session`, `ARC_SESSION` or `ASH_SESSION`, or else of Claude Code, or else of the
Git worktree that you are in, or of the directory if it is in none. The same name on another machine is
another session.

## Arguments and options

{{options}}
