# ash run

```sh
ash run -C api -- cargo test --lib                       # a program and its arguments
ash run -C api 'cargo build && cargo test'               # a command line
ash run --shell 'for f in *.rs; do wc -l "$f"; done'     # a text for the shell
```

- After `--`, everything is passed on as it is, even `'$HOME'` or `'&&'`. Only `KEY=VALUE` before the program sets a variable.
- A single argument without `--` is a command line. `ash` reads it by itself, the same way on
  every system.
- `--shell` runs `sh -c` on Unix and `cmd /C` on Windows.
- Without `-C` or a name, it runs in the directory of `ash use`, or else in the current one.

## Command lines

- `a | b`: The output of `a` goes to `b`. It fails if either of them fails.
- `a && b`, `a || b`: `b` runs if `a` has succeeded, or if it has failed.
- `a; b` or a line break: One after the other. If only `a` fails, a line at the end says so.
- `KEY=VALUE a`: A variable for `a` alone.
- `> f`, `>> f`, `< f`, `2> f`, `&> f`, `2>&1`, `>&2`: As in a shell. What goes to a file is not
  shown.
- `'...'`, `"..."`, `\`: Quotes. Before a letter, `\` stays as it is, as in `.\x.exe`.

Everything else is refused, and nothing runs: `$VAR`, `$(...)`, `*`, `?`, `~`, `{a,b}`, `&`, `( )`,
`!`, `#`, heredocs, `if`, `for`, `cd`, `export` and the like. The message has the command to use
instead.

## Input

```text
ash @api -- python3 - <<'EOF'
print(1)
EOF
ash run -C api -C web 'python3 - < /tmp/check.py'    # one file for several directories
```

- A heredoc, `|` or `<` reaches the command as it would without `ash`, also once it has gone to the background.
- Only one directory can have it. With several, nothing runs, and the exit code is 125.
- A terminal is no input, and neither is a pipe in which nothing comes within a quarter of a second, unless a shell has
  made it for this very call: programs that start `ash` often leave one open.
- In a loop, a function or `{ }` with an input of its own, a command gets it if it asks for one, such as `python3 -` or
  `cat`. Any other leaves it alone, so that `while read` keeps its list, and a line says so.
- `--stdin` passes on whatever is there, and waits for it. Then the command does not go to the background.
- `< /dev/null` gives it nothing.

## Several directories

```sh
ash run -C api -C web -- git status --short
```

All are checked before anything runs. They run at the same time, 4 at most, and `-j 1` runs one
after the other. The output comes in the order of the command line, never mixed. One failure does
not stop the others, unless you add `--fail-fast`.

With names of `ash bind`, `ash @api -- cargo test` runs in one of them with its variables, and
`ash @all -- git status` in all. `-s api` and `-C @api` do the same, and `-C @api/src` is below it.
Options come before the command.

## Variables

`--env-file .env` reads variables for the command, so that no secret has to stand in it. Only the
path is recorded. Of two values, that of `KEY=VALUE` before the command counts, then that of
`--env-file`, then those of `ash use` or `ash bind` (values from their files count less), and
then those that `ash` itself has.

Values from the file are shown as `***`, but the log has them. `ash skills log` says which ones are
not hidden, such as what you type as `KEY=VALUE`.

The file has lines such as `KEY=value`, `export KEY=value  # comment`, `KEY='as it is, $ and \ too'`
and `KEY="a\tb"`, with `\n`, `\r`, `\t`, `\"`, `\\`, `\$` and `` \` ``. Values in quotes can have
several lines. A `$` or a `\` elsewhere is refused. The message names the line.

## Output

- Up to 2000 characters are shown whole, without colours.
- Of a longer failure, you see the lines that look like errors with what belongs to them, and the
  end. If no line looks like one, `ash` says so.
- Every failed test that the log names is shown, or listed with its line. If there is no room, the
  last line says how many are missing.
- Many failed tests, as of pytest, are listed with their lines in the log, those with the same
  reason together above it. If not all reasons fit, each has its first line.
- `[ash: result file]` and the lines with `|` below it have the reason from the XML files of Gradle
  or Maven, so there is no need to open these. Tests that the log does not name, as with `gradle
  -q`, come first. Only files written during the run count. If none has the reason, a line says so.
- Of tests that have passed, only what the tool counts at the end and its warnings are shown, and of
  what else was printed the last 5 lines, without those of a progress display.
- Any other longer success is shown up to `--max-chars`, or else its last 20 lines.
- `[ash: lines 22-240 left out]` marks what is missing. `ash log 12:22-240` prints it.
- `Full log: ash log 12:22-240` at the end leads to the first error that is not shown, if there is one.
- `[ash: 24 more like this: src/a.rs:2:15, 3:15]` has the places of
  the same warning.
- What only `ard` or `aed` print is shown as it is, up to 30000 characters for the whole call.
- If the same command has failed here before, only the failures that are new or different are shown,
  and one line for each of the others. `--full` shows all, and `ash skills again` explains it.

`exit=N` in the first line becomes `timeout`, `signal=SIGSEGV`, `spawn-error` (not found or
not executable), `interrupted`, `stopped` (by `ash stop` or `ash end`),
`cancelled` (by `--fail-fast`), `output-limit` (more than 1 GB) or `lost` (see `ash skills
status`). With `--json`, it is `status`.

## Commands that take long

```text
[api] #12 /repo/api DETACHED -> job: api-build-7f3a (running 15.0s)
   Compiling serde v1.0.215
[ash] Command still running in background.
      Wait: `ash wait api-build-7f3a --timeout 60s`
```

15 seconds after the call, `ash` returns with exit code 75, and what still runs goes on. In
`ash run ... && NEXT`, `NEXT` then does not run. `ash wait 12` prints the result as `ash run` would
have done, and `ash stop 12` ends it. If one of several directories has failed, the exit code is
that of the failure.

- `--detach-after 60s` waits longer, and `--detach-after off` until the end.
- `--timeout` is the limit after which a command is ended, also in the background: 30 minutes,
  or 110 seconds with `--detach-after off`.
- For something that has no end, such as a server, use `ash start`.

## What is left

At the time limit, and if `ash` is interrupted or killed, the command and everything it has started
is asked to end, and killed 2 seconds later. When a command has ended by itself, processes that it
leaves behind and that still hold its output are ended after half a second. If their output goes to
a file, they go on, and so does a daemon such as that of Gradle: `ash` says so, `ash status` lists
them, and `ash stop 12` or `ash end` ends them. `ash skills stop` says how to start one that has to
outlive the session.

## Arguments and options

{{options}}
