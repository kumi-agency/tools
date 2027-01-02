# arc

Runs commands and moves files on other machines through `ssh`. A machine with a name is a node.

```sh
arc push . linux:@ && arc run -n linux -C @ -- cargo test    # send what has changed, and run a command there
arc push @web linux:@web                   # the same for a directory with a name of ash bind
arc push . linux:api                       # into a directory with a name that you choose
arc run -n linux --script ./fix.sh         # run a script of this machine there
arc run -n linux -n gpu -- cargo test      # on two nodes at once, or on every one with --all
arc pull linux:api/out ./out               # get a file or a directory
arc start linux:api-srv --wait-port 3000 -- npm start    # a server, without a time limit
arc wait linux#12                          # the result of a command that goes on
arc log linux#12:22-240                    # lines 22 to 240 of what job 12 has printed
arc log linux:api-srv --tail 50            # the last 50 lines
arc stop linux:api-srv                     # end it
arc status                                 # which nodes answer, and what runs there
arc forward -n linux 3000                  # localhost:3000 here is localhost:3000 there
arc node add linux build@10.0.0.7          # a new machine
arc node doctor linux                      # what is wrong with it
```

- Always name the node with `-n`. Paths after `-C` and `NODE:` are those of the node.
- After `--`, every argument reaches the program as it is. Put quotes around a whole line with `&&`, `|` or `>`,
  and use `--shell '...'` for `$VAR`, `*.rs` or `for`.
- Exit code 75: the job goes on, also without a connection. Use the `arc wait` command that is printed, and never
  start it again. 125 is `arc` itself, or a node that does not answer.
- Leave out `| tail` and `2>&1`: behind a pipe, a failed test counts as passed. The whole log stays on the node,
  for `arc log` if you need more.
- `linux:@` and `-C @` are a directory there that only this worktree has, so nobody else's push replaces it. Push
  again after each change here: a run takes the files that are there, and names those that you have changed since.

`arc skills COMMAND` prints everything about one command. `arc skills rules` has what holds for all: several nodes,
paths, secrets, other agents, exit codes, JSON, options, and work with the other tools.
