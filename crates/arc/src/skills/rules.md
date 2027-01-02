# arc: what holds for all commands

The first line of a result has the number of the job, the whole path and the result. The exit code of `arc` is
that of the command. `arc` needs `ssh` here, and runs on Linux (x86_64, aarch64), macOS (Apple silicon) and
Windows (x86_64), on both sides.

## How to work with it

- Always name the node with `-n`, also if there is only one.
- With several nodes, read the last lines first: they name every node that has failed, did not answer or
  still runs, with the command to go on. The exit code is 0 only if all is well on each.
- **Paths after `-C` and `NODE:` are those of the node.** A relative one counts from the workdir of
  the node, which is its home directory unless `arc node add` was told otherwise. Put a path with `~`
  into quotes, or your own shell puts your home directory there.
- After `--`, every argument reaches the program as it is. There is no second shell, so do not add
  quotes for one. Put quotes around a whole command line with `&&`, `|` or `>`.
- For anything only a shell can do, such as `$VAR`, `*.rs` or `for`, use `--shell '...'`. For more than
  a line or two, write a script here and use `--script`.
- **A job does not end with the connection, and not with `arc`.** After Ctrl-C, a time limit of your
  host or a lost network, it goes on. Exit code 75 says so and prints the `arc wait` command that gets
  the result. Never start it again instead. Only `arc stop`, its time limit or a restart of the node
  ends it.
- If you do not know its number any more, `arc status NODE` lists the latest jobs first.
- Do not add `| tail` or `2>&1`: behind a pipe, a failed test counts as passed, and `&&` goes on. A long output is
  cut on the node around the lines that look like errors. The whole log stays there, for `arc log` if you need more.
- Commands have no input, so one that asks a question does not hang.
- Other agents may use the same node. `arc stop NODE --all` only ends the jobs of your session. `NODE:@` and `-C @`
  are a directory there that only your worktree or jj workspace has. In one that you have named yourself, `arc push`
  stops if the files there came from another workspace, and `arc run` if they have replaced yours.
- **`arc run` takes the files that are there.** If it names files that changed here since the push, push and run again.
- Do not write secrets into a command, and let none be printed: the node keeps both for 7 days.
  `--env-file` reads them from a file of the node.
- With `--json`, each command prints `ok`, `data`, `truncated`, `next` (the words of a command that goes
  on) and `error` with `code` and `message`. `arc skills wait` has the fields of a job.

Exit codes: that of the command; 75 it still runs, or the connection is lost and nobody knows yet;
124 the time limit; 125 `arc` itself, or a node that does not answer; 126 not executable; 127 not
found; 128 + N ended by signal N.

{{together}}

## Options of every command

{{options}}
