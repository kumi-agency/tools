# aed write

```sh
aed write docs/plan.md <<'AED'
# Plan
AED
```

To keep what a program prints: `PROGRAM | aed write src/table.rs`.

- What comes on standard input is the whole content from then on. Nothing in it is a directive.
- The file can be new, with new directories above it, or not. Of one that is there, only the lines that differ are
  written, so its encoding, its line breaks and whether it ends with one stay.
- If standard input is empty, nothing is written and the exit code is 1, since the program before the `|` has likely
  failed. To empty a file, or to make an empty one: `aed write --empty FILE </dev/null`. Empty lines are content.
- To change a part of a file, use `aed apply` or `aed replace`: that is shorter, and it fails if the file is not as you
  think.
- It takes one file at a time. `aed undo` works.

## Arguments and options

{{options}}
