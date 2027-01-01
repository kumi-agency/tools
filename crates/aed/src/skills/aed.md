# aed

Edits files by exact text, all or nothing. You need not read a file first.

```sh
aed apply src/a.rs src/b.rs <<'AED'
@@ file src/a.rs
@@ replace
let limit = 200;
@@ with
let limit = config.max_lines;
@@ after
use std::io;
@@ insert
use crate::b::parse_header;
@@ move parse_header to src/b.rs after Reader::open
AED
```

Each old text has to be there exactly, and exactly once: `@@ replace all`, `@@ replace 5` and
`@@ replace in Reader::open` say otherwise. Other edits are `delete`, `before`, `append`, `create` for a new file,
`symbol NAME` with the new code of a whole function, `regex`, `section` of Markdown, `json set PATH` and `xml text PATH`.

```sh
aed replace 'old' 'new' src/a.rs     # one short text
aed rename old_name new_name src     # a word in all files there; --preview shows it first
aed write src/a.rs <<'AED'           # the whole content, of a new file or not
aed diff src/a.rs <<'AED'            # what apply would do, without writing
aed retry ID src/a.rs <<'AED'        # after a failure: only the correction
aed undo ID src/a.rs src/b.rs        # take a change back
```

- Name every file on the command line, and quote the word: `<<'AED'`.
- Put all changes of one task into one command. To move code, use `@@ move`; do not type it again.
- If it fails, nothing is written. Run the `aed retry` command that it prints, with only what was wrong.
- Only files below the current directory can be changed, or those of another one with a name: `@lib/src/a.rs`.

`aed skills COMMAND` prints everything about one: `apply` has all edits, `replace`, `write`, `rename`, `diff`, `retry`,
`undo`.
`aed skills rules` has what holds for all: protected files, other repositories, exit codes, options, and work with the other tools.
