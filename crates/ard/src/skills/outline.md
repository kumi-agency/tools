---
name: ard-outline
description: Lists the files of a directory with what each defines, the functions and types of a source file, the sections of a Markdown file, or the keys of a JSON, YAML or TOML file, each with its lines, using ard outline. Use it instead of ls, find, tree or wc in a repository that you do not know, and before you read a long file.
---

# ard outline

```sh
ard outline                         # the current directory
ard outline src/net                 # one directory
ard outline --max-chars 2000        # fewer names; enough to see which files there are
ard outline src/a.rs                # the symbols of a source file
ard outline README.md               # the sections of a document
ard outline src/a.rs src/net        # several at once, within one budget
ard outline v1.0:src/a.rs           # what a file defined in a release
```

Then read what you need by its lines, `ard read FILE -s START -e END`, or by its name,
`ard symbol FILE NAME`.

## Directories

One line per file: its name, how many lines it has, and what it defines, as in
`reader.rs 120 | Reader{open, close}, parse, +3`. Members of a type are in braces, and
`+3` means that there are 3 more names: tests and short functions are left out first.
Constants are only named if there is nothing else. The files of a directory follow a line
with its path; those that `ard` cannot parse share the line `others:`, which gives only the
number if more than six have the same extension. Binary files and those over 20 MB have
no number of lines, and files over 1 MB no names.

A large directory is shortened to fit: `src/net/ 40 files (38 rs)` stands for a directory
that is not listed. Outline that one to look into it. With a larger `--max-chars` more is
listed. Files that `.gitignore` or `.ignore` exclude and hidden files are left out. Symbolic
links are listed with where they lead, but not followed.

## Source files

One line per symbol: first and last line, kind, qualified name and signature. Names are
qualified with `::` in every language. A symbol starts with the decorators, attributes and
doc comments directly above it; in Go, C, C++, Python, Ruby and Shell, with any comment there.
Fields, enum members, imports and local variables are not listed.

Languages: Rust, Python, TypeScript, TSX, JavaScript, JSX, Go, C, C++, Java, C#, Ruby, Kotlin,
Swift and Shell (`.sh`, `.bash`, `.zsh`, `.ksh`), told by the file extension. A shell script
without one goes by the `#!` in its first line if it is given as a file.

- Under a function, constant or property of 100 lines or more, lines marked `block` show its
  larger parts, from 10 lines on: calls with a closure, conditions, loops, JSX elements. Read
  just the one you need, by its lines or with `ard symbol FILE Scaffold`. Blocks count as
  symbols in the first line and for `--skip`.
- `next:` lists the remaining symbols, and files if there are several. If only a signature was
  cut, the outline is complete: `full signature:` is there in case you need the rest of it.
- `partial: could not parse line 7` means that this line was not understood, and symbols
  can be missing or incomplete around it. The cause is an error in the file, or syntax that
  the grammar does not know, such as C hidden in macros or parts of Zsh.
- Shell: variables that are set outside of functions are listed once, by name only.
- Kotlin and Swift: a property is listed if it has a getter, a computed value, observers, a
  closure or a value of several lines, or if a protocol, interface or abstract class asks for
  it. In Kotlin, `fun Hike.toEntity()` is `Hike::toEntity`, and members of an unnamed companion
  object are in `Companion`.

## Documents and data

- Markdown (also `.mdx` and `.mdc`): each line gives the first and last line of a section and
  its heading. A section includes those below it. `text before them: 1-6` in the first line are
  the lines above the first heading. Headings in lists, quotations and HTML are not listed.
- JSON (also `.jsonc`, `.json5` and `.jsonl`), YAML, TOML and lock files such as `Cargo.lock`:
  each line gives a key and the names of those below it, as in
  `4-7 scripts | 2 keys: build, test`. Values are left out, as they can be secrets. The items
  of a list are numbered from 0 and shown with their `name`, `title`, `id`, `uses` or `kind`.
  Large files are summed up; `ard symbol FILE KEY` finds what is not listed as well.
- YAML files with several documents and JSON Lines are lists. Comments in JSON, templates in
  YAML and files with errors are read as far as they can be.

Any other file is an `unsupported_language` error with exit code 2. Read it with `ard read`.
Files over 10 MB are refused, too.

## JSON

A file has `symbols`, each with `kind`, `name`, `start`, `end`, `depth`, `signature` and
`truncated_chars`, and `signature_lines` if its signature was cut. `partial`, `unparsed` and
`more_unparsed` tell which lines were not understood. A directory has `files`, `groups` (many
files of one type), `directories` (not listed) and `unreadable`. Several paths give `outlines`.

## Arguments and options

{{options}}
