# ash again

```sh
ash again                  # the latest build, test or the like, in all directories of that call
ash @web again             # the latest that ran in the directory with this name
ash again 12               # the run with this number, in its one directory
ash again 12 --full        # show the whole output, not only what has changed
```

- Without a number, it is what comes after a change: `aed apply FILE <<'AED' && ash again`. The test
  only runs if the change went well.
- What counts is the latest build, test, check or linter, whatever else has run since: a tool such as
  `cargo test`, `tsc` or `make`, or a script or task with such a word in its name, such as
  `./run-tests.sh` or `npm run lint:css`. Any other script counts if its output ends as that of a
  test runner, or once it has run twice, such as with `ash again 12`. Under `ash
  start`, such a script never counts. If something newer could have been meant, a line says so.
- If there is none, nothing runs, and the message has the latest runs with their numbers.
- Steps that change something are left out, so that nothing happens twice: after `aed undo && cargo
  test && git push`, it runs `cargo test`, and a line above the output names what was left out. If it is
  not clear what is left, as after `||` or in a loop, nothing runs. With a number, the run is repeated
  as it was, with everything in it.
- It only looks at what was called from the same Git worktree or Jujutsu workspace, wherever that
  ran, as with `ash run -C ../lib`. Other agents may use the same session in another one. Outside of
  any repository, it is what was called from the same directory, one above it or one below it.
- If builds or tests have run in several workspaces since the session began, nothing runs, since
  those of another one could pass without your change. The exit code is 125, and the message has
  one command for each. A directory with a name counts as a workspace, and so does a repository. The
  innermost one around a run is its own. A single call for several directories is no such case.
- `also failed, not run again: #9 pytest b.py (ash again 9)` names another test of this workspace that failed in the
  session and has not run since, neither by itself nor as a part of a later run that `ash` recognises. It may be that of
  another agent. With a number, this line is left out. With `--json`, it is `also_failed`.
- The command, the directory and the limits are those of that run. `--timeout`, `--detach-after`
  and the other options below replace one of them, or say what to show.
- Variables are those that the session or the name has now. If the name stands for another
  directory by now, nothing runs, and the message has a command that names the directory.
  Files with variables are read again.
- `A=1 ash run -- CMD` gives a variable to that call alone: `ash again` runs without it and says so. After
  `ash run -- A=1 CMD`, it has it.
- `ash again srv`: a job of `ash start` starts in the background again, under the same name and with the same
  condition for when it is ready. If it still runs, use `ash restart`.
- What it has read from a heredoc or a pipe is not kept, so give that again: `ash again 12 < FILE`.
- After `ash end`, name the run by its number.

## With names

Say which one: `aed apply @web/src/a.ts <<'AED' && ash @web again`. That repeats the latest
build or test in this directory or below it, whoever ran it and from wherever, and never one of
another name. `ash @web -- again` runs a program called `again`.

## With a number

`ash` does not know whether that command may run twice. Look at it first if it sends,
deletes, publishes or migrates something. `ash status` lists the latest ones.

## When it fails again

```text
[api] #14 /repo/api exit=101 (9.9s)
[ash] again #12: cargo test
[ash] same command as #12: 1 new, 2 unchanged, 1 not seen this time; 320 lines
new:
---- parse_header stdout ----
thread 'parse_header' panicked at src/a.rs:40:5:
assertion `left == right` failed
summary, which has changed:
  test result: FAILED. 211 passed; 3 failed; 0 ignored; finished in 9.80s
unchanged since #12, first line of each:
  test read_block ... FAILED
  test write_block ... FAILED
not seen this time (fixed, or not reached):
  test open_file ... FAILED
[ash] full log: ash log 14
```

A command that fails again in the same directory only shows what is different, if that is shorter,
and never with `--json`, `--raw` or `--full`. It does not matter whether you use `ash again` or write
the same command again.

- `new` has every failure that is new or that says something else, such as another value. Line
  numbers, times, addresses, numbers of threads and of items in a list, temporary paths and the order
  do not count.
- Each failed test counts once. `summary` has the lines in which the tool itself counts. If it counts
  more than there are here, read the log: a failure may have a form that `ash` does not know.
- `unchanged` names the others. `ash log 14` shows them with all details.
- `not seen this time` is no proof: a build that breaks off early reaches fewer tests.
- The first line, the exit code and the numbers are always there. Zero new failures with exit
  code 101 is still a failure.
- `--full` shows the output as usual, and `ASH_DIFF=off` does so for all commands.

## Arguments and options

{{options}}
