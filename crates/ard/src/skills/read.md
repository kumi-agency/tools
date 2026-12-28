---
name: ard-read
description: Prints lines of text files, pages of PDF files, cells of Jupyter notebooks and the errors in logs with ard read, within a character budget. Use it instead of cat, sed -n, head or tail to read one or several places in files, a file as it was in a commit, or long output of a build or test run.
---

# ard read

```sh
ard read src/a.rs                       # a whole file, up to the budget
ard read src/a.rs -s 40 -e 80           # lines 40 to 80, both included
ard read src/a.rs:10-40,80-95           # two ranges of a file
ard read src/a.rs:10-40 src/b.rs src/c.rs:200-   # a range, a file, from line 200 on
ard read src/a.rs src/b.rs -n 30        # the first 30 lines of each
ard read src/a.rs --tail 20             # the last 20 lines
ard read src/a.rs:10-40 -N              # only the code, without line numbers
ard read HEAD~3:src/a.rs:10-40          # as it was three commits ago
ard read manual.pdf:3-5                 # pages 3 to 5
ard read out.log --log                  # start, end and errors of a log
cargo test 2>&1 | ard                   # the same for output that is piped in
```

`ard FILE` is short for `ard read FILE`, but a command name wins: `ard ./search` reads a file
called `search`. As in head and tail, `ard read FILE -20` prints 20 lines, and
`ard read FILE -n +20` starts at line 20. `-s`, `-e` and `-n` hold for every file.

## Output

The first line tells where the lines are and how many the file has. Then each line of code
follows its number and a tab. `--` stands between ranges. Lines are printed in the order of
the file and once, also if ranges overlap.

- All places share one budget. Output that does not fit ends with `next:`, the command for
  everything that was not reached. Run it as it stands.
- A line over the line limit is cut and marked in place. `rest of line N:` is the command
  for the first such line if `next:` is not.
- With `-N`, the code is printed as it is in the file. The first line still tells where it
  starts and ends, and a line such as `-- lines 80-95` starts the next range. A line `--`
  stands before commands such as `next:`.
- What cannot be read is reported on standard error, with exit code 2. The rest is printed.
- Files that are not UTF-8, or UTF-16 with a byte order mark, are decoded with a guessed
  encoding, which the first line names. Invalid bytes in UTF-8 text are replaced by U+FFFD
  and counted in the first line. Files with a NUL byte in the first 4 KB are refused as binary.
- A start past the end of the file is an error. An existing file whose name looks like
  `a.rs:40` is read whole.
- `src/a.rs:40:7`, as compilers print it, is line 40. For all of the function around it, use
  `ard symbol src/a.rs:40:7`.
- PowerShell splits arguments at commas, so `'a.rs:10-40,80-95'` needs quotes there.

## Notebooks and PDF files

A notebook is shown as its cells with their text output; images and other data are only named.
Its line numbers are those of the file, where each line is a JSON string, unless the first
line says that they count the lines shown. To edit one by its number, look at it with `--raw`
first, which shows the file as it is. `--col` always reads that. Of an output of more
than 50 lines, the first 30 and the last 10 are shown, with the command for the rest.

Of a PDF, the text is shown page by page, without line numbers. Pages take the place of
lines, also for `-s`, `-e` and `-n`. Pages that are only images, such as scans, have no text
to show, which is said in their place. Columns are read one after the other, and tables row
by row, with two spaces between cells. This can be wrong, above all for formulas, vertical
text and cells of several lines. Characters whose meaning the PDF does not say are U+FFFD,
counted in the first line. Refused are PDF files with a password or over 256 MB, and those that
take more than 10 seconds or 1 GB of memory.

## Earlier versions

`HEAD~3:src/a.rs` is the file as it was in that commit, and `:src/a.rs` as it is staged. In
jj, use `-r`, which holds for all files that are given: `ard read -r @- src/a.rs`. This is the
same for `outline`, `symbol` and `blame`.

- The path counts from the current directory or from the root of the repository. If both
  exist, that is an error which gives `HEAD:./a.rs` and `HEAD:../a.rs` to choose from.
- A file on disk that has such a name itself wins. On Windows, a single letter before the
  colon is a drive.
- A file that did not exist then is an error. One with a conflict that jj recorded is printed
  with its markers.

## Logs and output of commands

With `--log`, and for `COMMAND 2>&1 | ard` or `ard -`, a text that does not fit the budget
is shown by its start, its end and the lines that look like errors, with what belongs to
them. That takes about half of the budget, or more if there are many errors. A line such as
`[ard: lines 19-400 left out: 2 errors, 5 possible]` stands for the rest: `errors` have a form
that tools use, `possible` ones only hold a word such as `failed`. Of a file, lines have
numbers, `:` marks errors, and `next:` reads what was left out.

- An error can be missed, or a line taken for one, so none recognised does not prove success.
  Warnings are not looked for. Of a line, only the first 64 KB are searched.
- If there are more errors than fit, those that say something new come first. The first line
  counts all of them.
- Colours, overwritten progress messages and the times of GitHub Actions are left out. Equal
  lines in a row are shown once, with their number.
- The exit code of a pipe is that of `ard`, unless bash or zsh ran `set -o pipefail` before.
  What was left out of a pipe is gone. This keeps both:
  `COMMAND > out.log 2>&1; echo "exit code $?"; ard read out.log --log`
- Input is read to its end, so `ard` waits as long as something holds the pipe open. For a
  command that does not end, use `timeout 60 COMMAND 2>&1 | ard`. On Linux and macOS, `ard`
  prints what it has read if it is told to stop, though not if it is killed.
- A pipe cannot be read in parts: `-s`, `-n` and lines are errors there.
- `ard` alone prints its help unless a pipe or a file is its standard input. `ard -` always
  reads standard input.

## JSON

- `data` has `path`, `start`, `end`, `total_lines`, `remaining_lines`, `encoding`,
  `encoding_guessed`, `replacements` (invalid bytes) and `lines`, each with `n`, `text` and
  `truncated_chars`, above 0 if it was cut. Numbers are there also with `-N`.
- More than one file: `data.files`, each with these fields, an `error`, or `"skipped": true`
  if the budget was spent before. If one failed, `ok` is `false`.
- `format` is `notebook` or `pdf`. Lines with `"heading": true` are not part of the file. A
  page of a PDF is one line, whose text has line breaks.
- A log has `error_lines`, `possible_error_lines` and `left_out`. `path` is `null` for a pipe.

## Arguments and options

{{options}}
