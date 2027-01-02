# arc run

```sh
arc run -n linux -C api -- cargo test --lib                      # a program and its arguments
arc run -n linux -C api 'cargo build && cargo test'              # a command line
arc run -n linux --shell 'for f in *.rs; do wc -l "$f"; done'    # a text for sh there
arc run -n linux --script ./fix.sh -- first second               # a script of this machine
```

- After `--`, everything reaches the program as it is, even `'$HOME'`, `'&&'` or a line break. Only
  `KEY=VALUE` before the program sets a variable.
- A single argument without `--` is a command line with `|`, `&&`, `||`, `;`, `KEY=VALUE`, quotes and
  the usual redirections. Variables, patterns, `$(...)`, `&`, `cd` and the like are refused, and then
  nothing runs. A pipeline fails if any part of it does.
- `--shell` runs `sh -c` on the node, or `cmd /C` on Windows.

## Input

A heredoc, `|` or `<` goes along, to every node: `arc run -n linux -- python3 - < a.py`. It has at
most 8 MB. In a loop, a command gets the input of the loop only if it asks for one, as `cat` does.

## Scripts

`--script FILE` sends a script of this machine along, so there is no need to push or to quote it.

- Without a `#!` line, the extension says what runs it: `.sh`, `.bash`, `.zsh`, `.fish`, `.py`, `.js`,
  `.rb`, `.pl` or `.lua`, and on Windows also `.ps1`, `.bat` and `.cmd`. Without both, it is `sh`.
- `@web/fix.sh` works as in `arc push`.
- It runs in the directory of `-C`. Other files it needs have to be there.
- It has at most 1 MB, and stays there for 7 days, where only its user can read it.

## Several nodes

```sh
arc run -n linux -n gpu -C api -- cargo test
arc run --tag gpu --tag lab -- uname -a                  # every node that has both tags
arc run --all --skip-offline -- uptime                   # every node that answers
arc run --all -j 1 --fail-fast --detach-after 10m --script ./fix.sh     # one after the other
```

```text
[linux] #12 /home/build/api exit=0 (3.2s)
...

[gpu] unreachable: connection timed out

[arc] 3 nodes: 1 ok, 1 unreachable (gpu), 1 still running (arm)
      Wait:  `arc wait arm#7`
      Retry: `arc run -n gpu -C api -- cargo test`
```

- Each node has a group of its own, in the order of `-n`, or else by name. **Read the last lines first:**
  they name every node on which something is not as it should be.
- `linux`, `macos`, `x86_64` and `aarch64` are tags that nodes have by themselves.
- If a name or a tag is unknown, nothing runs anywhere.
- A node that does not answer does not stop the others. `Retry:` has the command for those on which
  nothing was run. Do not repeat the whole call.
- The exit code is that of the first failure in the output, or else 125 if nothing was run on some node, or
  else 75 if a job still runs. **It is 0 only if all have succeeded.**
- With `--skip-offline`, a node that does not answer is only listed. One that refuses the login still
  counts.
- A job that goes on after `--detach-after` gives its place in `-j` to the next node.
- `--fail-fast` ends the command on the others after a failure, and starts it nowhere else. It only
  works until `arc` returns or is interrupted, so nothing is started either after a job that
  outlasts `--detach-after`. Give enough time.
- `arc push` has one destination, so call it for each node.

## Where it runs, and with what

- If the directory of `-C` is missing, nothing runs.
- Variables are those of the login shell of the node, as they were when the node was added. After a
  change there, such as a new program on `PATH`, call `arc node refresh NODE`. Variables of this machine
  do not get there.
- `--env-file PATH` reads more of them from a file **of the node**, at each start. If the command prints
  one of their values, `***` stands there, except for short and common ones. The log on the node has them.
- Of two values, that of `KEY=VALUE` before the command counts, then that of `--env-file`, then
  `--env` of `arc node add`, and then that of the login shell.

## What takes long

15 seconds after the call, `arc` returns with exit code 75, and the command goes on. `arc wait
linux#12` prints the result as `arc run` would have done. `--detach-after 60s` waits longer.

- The node keeps the time of `--timeout`, whatever becomes of the connection.
- Only that, `arc stop`, a restart of the node or more than 1 GB of output (not with `--timeout 0`)
  ends a command.
- For something that has no end, such as a server, use `arc start`.

## If the connection fails

- `arc` tries for 10 seconds to get it back, and then returns with 75 and the `arc wait` command. The
  job goes on.
- If the connection is lost before the number of the job is known, the message says `may not have
  started` and has an `arc wait NODE --request ID` command. That either gets the result, or says with 125
  that the command was not started. Only then run it again.
- However often `arc` tries, the command runs once.
- If the node does not answer from the start, nothing was run, and the exit code is 125.

## Output

- Up to 2000 characters are shown whole. Of a longer failure, you see the lines that look like errors
  with what belongs to them, every failed test by its name with its reason, and the end. Of tests that
  have passed, you see what the tool counts at the end and its warnings. Any other longer success is shown
  up to `--max-chars`, or else its last 20 lines.
- `[arc: lines 22-240 left out]` marks what is missing. `arc log linux#12:22-240` prints it. At the end,
  `Full log:` has lines only if an error is not shown.
- `--raw` prints everything as it came, except for values of `--env-file`.
- `exit=N` in the first line becomes `timeout`, `signal=SIGSEGV`, `spawn-error` (not found or not
  executable), `stopped` (by `arc stop`, or when the node was shut down), `output-limit` or `lost` (the
  node has crashed), both with exit code 125. `arc skills wait` has the fields of `--json`.
- Other exit codes: 124 the time limit, 126 not executable, 127 not found, 128 + N signal N.

## Arguments and options

{{options}}
