# ard parse

```sh
ard parse src                   # all files below src, with their functions and types
ard parse src -g '*.rs' -e unwrap   # only some names, and only files with a match
```

It prints one line of JSON, for a program that looks through code. To read code yourself, take `ard outline`,
`ard symbol` and `ard search`. In a script of `ash eval`, `ash.files`, `ash.symbols` and `ash.search` are built on it.

`data.files` has for each file:

- `path`, `language`, which is `null` if `ard` finds no symbols in it, and `text`, whole, with `\n` as line break.
- `test`: whether its name or directory says that it holds tests.
- `no_code`: the ranges of `text` that are comments or strings, as `[start, end]` in UTF-16 units, as JavaScript
  counts. What is filled into a string, as in `${x}`, is code.
- `symbols` in the order of the file, each with `kind`, `name` such as `Reader::open`, `start`, `line`, `end`,
  `signature`, `parent` and `test`. From `start` to `line`, which has the signature, are its comments and attributes.
  `parent` is the index of the symbol around it, or `null`.

Nothing is cut, whatever `--max-chars` says, but more than 32 MB of text is an error. Files that are binary or cannot be
read are left out in directories, and named in `data.skipped`. Those that `.gitignore` excludes and hidden ones are left
out, too.

## Arguments and options

{{options}}
