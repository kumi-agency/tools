---
name: ard-search
description: Finds the lines of files that match a regular expression with ard search, optionally with the whole function around each match, or only the names of the files. Also searches output that is piped in. Use it instead of grep, rg or git grep to look for a text, a name or its uses in a repository.
---

# ard search

```sh
ard search 'open|close' src     # lines with either word, below src
ard search 'fn \w+\(' src/a.rs src/net   # in a file and a directory
ard search open_file -W         # the function or type around each match, whole
ard search open -c              # how many matching lines each file has
ard search open -l -g '*.{rs,toml}' -g '!src/net'   # names of some files only
ard search -F 'close(' src      # plain text instead of a pattern
ard search -rnE 'open|close' src --include='*.rs' -A3   # as written for grep
cargo test 2>&1 | ard search FAILED   # lines that a command prints
```

If a name may be common, start with `-c` or `-l`, then narrow the search with a path, `-g` or
a longer pattern. For a definition, use `ard symbol NAME`.

## Pattern

PATTERN has the syntax of the Rust regex crate and is matched against one line at a time:

- `foo|bar` finds foo or bar; in grep that is `foo\|bar`.
- `foo\(` finds `foo(`; in grep that is `foo(`.
- `\d`, `\w` and `\b` work, for all of Unicode. Look-around, `(?=x)`, and backreferences, `\1`,
  do not.

Put `--` before a pattern that starts with `-`. Git Bash on Windows turns a leading `/` into a
path: write `[/]api` for `/api`, and `-g ./src` for `-g /src`.

## Options of grep and ripgrep

Commands written for them mostly work as they are. Options for what is the case anyway, as
in `grep -rnHhsEP --color`, change nothing. What `ard` does not have, such as `rg --column` or
`rg -U`, is an error that gives the command that works. Some differ:

- `-c` counts lines, also with `-o`, and wins over `-l`. `-L` wins over both.
- To follow links, as `rg -L` and `grep -R` do, use `--follow`; `grep -r` does not.
- A file has to pass both `-t` and `-g`; neither holds for a file given as PATH.

## Output

The first line gives the total, as in `matches 1-20 of 137 in 5 of 23 files`. Then the
lines follow the path of their file, each with its number, a `:` if it matches, and a tab.
`-o` shows no context and no empty matches. Of a long line, the part around the match is shown.

- Results are in the order of the given paths, then in path order. Output that does not fit
  ends with `next:`, the command that continues it. Run it as it stands.
- Left out are files that `.gitignore` or `.ignore` exclude, also outside of git, hidden and
  binary files (PDF, too) and symbolic links. A file given as PATH is always searched; a binary
  one is an error. Notebooks are searched as JSON.
- The exit code is 1 if nothing matches. It is 2 if something could not be read, also if there
  are matches: those are printed, the total is `at least` that number, and the error goes to
  standard error. With `-q`, one match is enough for 0.
- `-l` and `-c` list all files with a match, up to the character budget, as `src/a.rs`, or
  `src/a.rs:12` for 12 matching lines. Here, `-m` and `--skip` count files.
- JSON has `total_matches`, `total_files`, `remaining_matches` or `remaining_files`, and `files`.

## Output of a command

`COMMAND | ard search PATTERN` searches what COMMAND prints, to its end, and `-` as PATH does
so in any case. The first line tells what was searched: `3 matches in stdin`, or `in 2 files`.

- A PATH wins over a pipe. So do `ard search -r`, `-g`, `-t` and all options about directories:
  with them, the current directory is searched.
- In a loop, a function, an `if` or a script that a pipe leads into, add `-` to search all that
  is left in the pipe or `.` for the current directory. Without either, that is an error. On
  Windows, the pipe is searched there.
- A pipe of a program that is no shell is searched if something comes within 0.25 seconds.
- `| stdin not read` or `| stdin was empty` in the first line means that the current directory
  was searched although there is a pipe; `stdin` in JSON. If you meant the pipe, add `-`.
- What was not shown is gone, without a `next:`. The last line tells how to save the output.
- Only `-q` stops at the first match, as for `tail -f app.log | ard search -q ready`. If told to
  stop, `ard` prints what it has found, except on Windows.
- The exit code is that of `ard`, whether COMMAND failed or not. To find the errors in a long
  output, use `COMMAND 2>&1 | ard`.

## Some files only

Quote the glob of `-g`, and repeat it for several; the last one that matches a file decides:

- `-g '*.{ts,tsx}'`: by name, on every level
- `-g 'src/**/*.rs'`: by path, from the current directory or from PATH
- `-g src -g '!src/gen'`: a directory, without a part of it

It only narrows: for ignored or hidden files, add `--no-ignore` or `--hidden`.

## Whole functions

`-W` shows the function or type around each match once and whole, even if that is more
matches than `-m` allows. Of one with more than 100 lines, it shows the innermost shorter block,
or else 3 lines on each side of the match, or as many as `-C` says, below a line such as
`@@ function run, lines 40-310`. It shows these lines, too, outside of functions and in other
files, Markdown and piped output included.

## Arguments and options

{{options}}
