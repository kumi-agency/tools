# aed replace

```sh
aed replace 'limit = 200' 'limit = 100' src/a.rs     # exactly one match
aed replace --all 'old_name' 'new_name' src/a.rs src/b.rs
aed replace --count 2 'a.b' 'a.c' src/a.rs           # exactly two matches
aed replace -E 'step\((\d+)\)' 'step($1, 0)' src/a.rs --all
```

- The old text has to be there exactly once, in all files together, unless `--count` or
  `--all` says otherwise. If not, nothing is written.
- It is plain text and can be a part of a word. For whole words, use `-E '\bname\b'`.
- The texts can start with a dash. If one is the name of an option, put `--` before both.
- For text with single quotes or of several lines, use `aed apply`, where nothing has to be
  escaped.
- If it fails, give the whole command again, or only what was wrong to the `aed retry` command that it prints, as for
  `@@ replace`. `aed undo` works.

## Arguments and options

{{options}}
