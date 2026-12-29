# ard: what holds for all commands

`ard FILE` is short for `ard read FILE`, and `ard ./NAME` reads a file with the name of a command.

`read`, `outline`, `symbol` and `blame` also take a file as it was in a commit, written as
in git: `ard read HEAD~3:src/a.rs`.

For another repository or worktree, `bind` a name once: `ard bind web ../web`. Then use
`ard @web diff` or `ard read @web/src/a.rs`. `unbind` takes the name away.

`shims`, `exec` and `env` are for whoever starts an agent: they let `cat`, `sed`, `head`,
`tail` and `grep` answer like `ard`.

## How to work with it

- Use `-W` for a name with few matches. If there may be many, search first without it.
- In a long source file, take the outline first, then only the symbols you need. Functions
  of 100 lines or more are listed with their larger parts, marked `block`.

## Reading the output

- A line of code is its number, a tab and the code. A mark after the number tells a match
  (`:`), an added (`+`) or a removed line (`-`). `-N` leaves the numbers out of `read`,
  `symbol` and `search`.
- Output that was cut short ends with `next:` and the command for the rest. Run it as it
  stands instead of raising the limits.
- `--json` prints `schema`, `ok`, `command`, `data`, `truncated`, `next` and `error`, which
  is `null` or has a `code`, such as `io` or `usage`, and a `message`.

Exit codes: 0 success, even if cut short; 1 nothing found; 2 error, such as wrong usage or a
file that is unreadable, binary or of an unsupported language; 3 several symbols have the
name: take a longer one from the list, or add `--line N`.

## With the other two, if they are installed

- Read code and history with `ard`, change files with `aed`, build and test with `ash run`.
- Call `ard` and `aed` directly, not through `ash run`. Do not pipe a build or test into
  `ard`: `ash` keeps the exit code and the whole log.
- After a change, test in the same call: `aed apply FILE <<'AED' && ash again`.

Without `ash`, `cargo test 2>&1 | ard` shows the start, the end and the errors. The rest is
gone, and so is the exit code, unless `set -o pipefail` is on. This keeps both:
`cargo test > out.log 2>&1; echo "exit code $?"; ard read out.log --log`

## Options of every command

An option wins over its variable. Limits are whole numbers from 1.

{{options}}
