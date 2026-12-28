---
name: arc
description: Runs commands on one or several other machines through ssh with the arc command, moves files there and back, and keeps long jobs running when the connection fails. Use it instead of ssh HOST COMMAND, scp, rsync or ssh -L whenever you build, test, run or look at something on a remote machine, start a server or a long experiment there, or bring a result back.
---

# arc

```sh
arc push . linux:api                                   # what has changed here, to the node
arc run -n linux -C api -- cargo build --release       # run it there
arc pull linux:api/target/release/app ./app            # and bring the result back
```

```text
[linux] #12 /home/build/api exit=101 (3.2s)
...
[arc: lines 22-240 left out]
...
[arc] 2 error lines recognised, all shown. Full log: arc log linux#12:22-240
```

`linux` is a node: a machine with a name. `arc node ls` lists them, and `arc node add linux
build@10.0.0.7` adds one, also behind a jump host or a NAT (`arc skills node`). `arc` needs `ssh` here,
and runs on Linux (x86_64, aarch64), macOS (Apple silicon) and Windows (x86_64), on both sides.

The first line has the number of the job, the whole path and the result. The exit code of `arc` is that of
the command.

## Commands

```sh
arc run -n linux -C api -- cargo test      # run a command there
arc run -n linux --script ./fix.sh         # run a script of this machine there
arc run -n linux -n gpu -- cargo test      # on two nodes at once, or on every one with --all
arc start linux:api-srv --wait-port 3000 -- npm start    # a server, without a time limit
arc wait linux#12                          # the result of a command that goes on
arc log linux#12:22-240                    # lines 22 to 240 of what job 12 has printed
arc log linux:api-srv --tail 50            # the last 50 lines
arc stop linux:api-srv                     # end it
arc status                                 # which nodes answer, and what runs there
arc push . linux:api                       # send what has changed
arc push @web linux:web                    # the same for a directory with a name of ash bind
arc pull linux:api/out ./out               # get a file or a directory
arc forward -n linux 3000                  # localhost:3000 here is localhost:3000 there
arc node add linux build@10.0.0.7          # a new machine
arc node doctor linux                      # what is wrong with it
```

`arc skills COMMAND` prints everything about one of them.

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
- Do not add `| tail` or `2>&1`. A long output is cut on the node around the lines that look like
  errors, and the whole log stays there: use the `arc log` command that is printed.
- Commands have no input, so one that asks a question does not hang.
- Other agents may use the same node. `arc stop NODE --all` only ends the jobs of your session. Push each
  worktree into a directory of its own there, such as `api-fix`. `arc push` stops if the files there came
  from another one.
- Do not write secrets into a command, and let none be printed: the node keeps both for 7 days.
  `--env-file` reads them from a file of the node.
- With `--json`, each command prints `ok`, `data`, `truncated`, `next` (the words of a command that goes
  on) and `error` with `code` and `message`. `arc skills wait` has the fields of a job.

Exit codes: that of the command; 75 it still runs, or the connection is lost and nobody knows yet;
124 the time limit; 125 `arc` itself, or a node that does not answer; 126 not executable; 127 not
found; 128 + N ended by signal N.

To keep this text as a skill, here for Claude Code:

```sh
mkdir -p ~/.claude/skills/arc
arc --help > ~/.claude/skills/arc/SKILL.md
```

## Options of every command

{{options}}
