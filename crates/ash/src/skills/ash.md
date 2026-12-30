# ash

Runs commands in one or several directories. Long output is cut around the errors, and long commands go on in the
background.

```sh
ash run 'cargo build && cargo test'   # a command line, as one argument
ash run -C api -- cargo test       # a program and its arguments, in another directory
ash again                          # the last build or test once more
ash eval 'return ash.slots()'      # a script that runs commands and returns what matters
ash log 12:22-240                  # lines 22 to 240 of what run 12 has printed
ash log 12 --tail 50               # its last 50 lines
ash wait 12                        # the result of one that went to the background
ash start srv -- sleep 600         # a server, in the background
ash restart srv                    # stop it and start it anew, as after a change
ash stop srv                       # end it
ash use ./api                      # choose the directory for what follows
ash bind web ./web                 # give a directory a name, also for ard and aed
ash @web -- git status --short     # run there; `ash @all` for all names
ash unbind web                     # take the name away
ash status                         # where am I, what runs, what ran last
ash handover                       # where the work stands, after a break or a compaction
ash end                            # the task is done: end everything, keep the logs
ash stats                          # how much of all output was shown
```

- Leave out `| tail`, `| head` and `2>&1`: behind a pipe, a failed test counts as passed. If you need more than is
  shown, use `ash log`, and do not run it again.
- For what only a shell can do, such as `$VAR`, `*.rs` or `for`, use `--shell '...'`.
- Exit code 75: it takes more than 15 seconds and goes on. Use the `ash wait` command that is printed.
- After a change, test in the same call: `aed apply FILE <<'AED' && ash again`.

`ash skills COMMAND` prints everything about one command. `ash skills rules` has what holds for all: several
directories, exit codes, JSON, options, and work with the other tools.
