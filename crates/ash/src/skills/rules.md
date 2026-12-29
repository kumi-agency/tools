# ash: what holds for all commands

The first line of a result has the number of the run, the whole path and the result. The exit code is that
of the command. `ash` is no shell and no sandbox.

## With the other two, if they are installed

- Read code and history with `ard`, change files with `aed`, build and test with `ash run`.
- Call `ard` and `aed` directly, not through `ash run`, and do not pipe a build or test into `ard`: `ash` keeps the exit code and the whole log.
- After a change, test in the same call: `aed apply FILE <<'AED' && ash again`.

## How to work with it

- Name the directory with `ash use` or `-C`. A `cd` never lasts longer than its command.
- If you send calls at the same time, give each its `-C` or `@NAME`.
- With names, say what to test again: `ash @web again`.
- After `--`, every argument reaches the program as it is.
- Quote a whole command line with `&&`, `|` or `>`, or your own shell takes these.
- Do not add `| tail`, `| head` or `2>&1`. Long output is cut for you, around the lines that
  look like errors.
- Do not run a command again to see more of its output: use the `ash log` command that is printed.
- A command that fails again shows only the failures that are new or different, and one line for
  each of the others. `--full` shows everything.
- For anything only a shell can do, such as `$VAR`, `*.rs` or `for`, use `--shell '...'`.
- A command that takes more than 15 seconds goes on in the background. `ash` then returns with
  exit code 75, so what follows `&&` does not run, and prints the `ash wait` command that gets the
  result. Never start it again.
- To run a server, use `ash start` instead of `&`.
- For several calls of which you need only a part, use `ash eval`.
- Commands have no input, so one that asks a question does not hang.

Exit codes: that of the command; with several directories, the first that is not 0, in the
order given; 75 still running in the background; 124 the time limit; 125 `ash`
itself, and then nothing was run, or the log was too long; 126 not executable; 127 not found;
128 + N ended by signal N.

`--json` prints `ok`, `data`, `error`, `truncated` and `next`, the command that goes on.

## Options of every command

{{options}}
