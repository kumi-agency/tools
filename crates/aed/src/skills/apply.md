---
name: aed-apply
description: Makes any number of edits in one or more files with aed apply, given as exact text on standard input, all or nothing. It replaces, inserts, deletes and creates text, replaces or moves whole functions and types by name, and sets values in JSON, string catalogs and XML. Use it for every change of files that is more than one short text.
---

# aed apply

```sh
aed apply src/a.rs src/b.rs <<'AED'
@@ file src/a.rs
@@ replace in Reader::open
let limit = 200;
@@ with
let limit = config.max_lines;
@@ move parse_header to src/b.rs after Reader::close
@@ replace in parse_header
fn parse_header
@@ with
pub fn parse_header
@@ file src/b.rs
@@ before
use std::io;
@@ insert
use std::borrow::Cow;
AED
```

A line that starts with `@@ ` and one of these words is a directive. All lines up to the next
one are its text, exactly as they are, empty ones too: put no empty line between edits.

## Edits of text

- `@@ file PATH`: the file of the edits below, which the command line names as well; `*` is
  all of them, whose matches count together. Not needed for one file.
- `@@ replace`: old text, then `@@ with` and the new text. Text can start or end within a
  line. Nothing after `@@ with` deletes the old text, one empty line leaves an empty line.
- `@@ delete`: text to delete. Whole lines go without leaving an empty one.
- `@@ before`, `@@ after`: text to find, then `@@ insert` and whole lines to put there.
- `@@ block`: first lines, `@@ to`, last lines, `@@ with`, new text. Replaces all from the
  first lines to the next place where the last ones are, both included. Give whole lines.
- `@@ lines 42-97`: old text of these lines, or its first lines, `@@ to` and last lines;
  then `@@ with`.
- `@@ regex`: pattern, then `@@ with`. `$1` or `${1}` is a group, `${name}` is plain text.
  Syntax of the Rust regex crate; `^` and `$` match at every line.
- `@@ append`: lines for the end of the file.
- `@@ create`: content of a new file. Missing directories are made.
- `@@ section ## Usage`: a Markdown section with those below it. The new text follows, with
  its heading. If several have the heading, give its line: `@@ section in 40 ## Usage`.

After `replace`, `regex`, `delete`, `before`, `after` and `block`, `in 40-80` or
`in Reader::open` looks only there. Except for `block`, `5` before that is for exactly 5
matches, `all` for all of them: `@@ replace all in Reader::open`.

## Functions and types by name

- `@@ symbol Reader::open`: all of the new code, without the old one and without the type
  around it. It gets the indentation of the old one. Comments and attributes above it stay,
  unless the new code has its own.
- `@@ move NAME to PATH`: to the end of that file, which can be a new one or the same. Tests,
  the call of a main function, `module.exports` and a last `#endif` stay below it. A method
  goes to the end of the type of the same name there; if there is none, say where.
- `@@ move NAME after OTHER`, or `before OTHER`: next to another function or type.
- `@@ move NAME into TYPE`: to the end of a type, an `impl` block or a module.
- `@@ move NAME to PATH after OTHER`: both.

Nothing follows `@@ move`. Comments, attributes, decorators and overload signatures go along.
A type takes its `impl` blocks, extensions and Go methods in the same file with it, but with a
line, as in `Reader@12`, only what holds that line. Indentation and empty lines are set for the
new place. Several moves to one place stay in the order of the edits. Edits of the code that is
moved are given as if it stayed, for its old file.

A move is refused if the code shares a line with other code, or if the new place has something
of that name, unless the same command takes it away or it is an overload. Imports and calls are
not changed: lines that start with `check:` tell what the two files may need. They go by names
alone, so they can be wrong, and say nothing of other files.

`Reader.open` is the same as `Reader::open`. If several have the name, give a line of it:
`open@120`. Names work in files up to 10 MB in Rust, Python, TypeScript, JavaScript, Go, C, C++,
Java, C#, Ruby, Kotlin, Swift and Shell.

## Values in JSON, string catalogs and XML

The value follows on the next lines and takes the layout of the file. Everything else stays as
it is. JSON files can have comments and trailing commas.

- `@@ json set /scripts/test`: JSON for a key, new or not. An index is for an array; `/` in a
  key is `~1`, `~` is `~0`. `@@ json text PATH` takes a plain string, `@@ json add PATH` a value
  for the end of an array, `@@ json delete PATH` nothing.
- `@@ xcstrings ja Hello, %@`: translation of a key of a string catalog.
- `@@ xml text PATH`: plain text of an element. A path looks like
  `/resources/string[@name="title"]` or `item[2]`; `*` is any element, `/@name` at its end is an
  attribute, and without the first `/` it can start anywhere.
  `@@ xml set PATH` takes a whole element, `@@ xml add PATH` one for the end of that at PATH,
  `@@ xml delete PATH` nothing.

## Rules

- Text has to match exactly and exactly once. Only the indentation of whole lines can be
  another, if they are nested in the same way: then the new text gets that of the file, and the
  output says so. This is not done for `regex`, with a number or `all`, or when it is not clear
  where new lines belong, as with tabs and spaces mixed.
- A single line without its indentation is found as a part of the line, and nothing is moved.
  Give further new lines as they should stand in the file.
- Every edit is matched against the file as it was. The order does not matter, line numbers
  stay valid, and no edit can change what another one wrote. Two that change the same text are
  an error.
- If a line of your text starts with `@@ `, choose another mark for all directives:
  `aed apply notes.md --mark '%%' <<'AED'`, then `%% replace`, `%% with` and so on.
- Blocks of `<<<<<<< SEARCH`, `=======`, `>>>>>>> REPLACE` are read as well, with the path on
  the line above or in `@@ file`. Without old text, they make a new file.
- Patches of `*** Begin Patch` are read, too. A line after `@@` says where to look: in the
  function or type that starts there, or else below it. Line numbers there are not used. To
  delete or move a file is refused, with the command to use instead.
- If it fails, see `aed skills retry`.
- On Windows, Git Bash reads `\\` as `\` in a command that another program passes to it. If old
  text is not found for that reason, put the command in a file and run that.

## Files

- Refused always: `.git`, `.jj`, `.envrc`, `.env`, `.env.*` and `*.env`, except examples such as
  `.env.example`; binary and read-only files, and those over 100 MB. A link counts as what it
  leads to.
- `--allow-generated` is for lock files such as `go.sum` and any `*.lock`, and for files that
  `.gitattributes` or one of their first five lines marks as generated, or that git ignores in a
  directory such as `build`, `dist`, `node_modules` or `target`.
- Line breaks, encoding and the end of a file stay. New lines get the line break of their place.
  UTF-8, and UTF-16 with a byte order mark, are recognized. In others, new text that is not
  ASCII needs `--encoding`.

## Arguments and options

{{options}}
