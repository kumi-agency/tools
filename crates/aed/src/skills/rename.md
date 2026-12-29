# aed rename

```sh
aed rename old_name new_name src --preview    # the new lines, nothing is written
aed rename old_name new_name src              # do it
aed undo ID src                               # take it back
```

```text
renamed old_name to new_name: 8 places in 2 files (undo: k3f9m)
src/a.rs: 5
src/b.rs: 3
check: longer words with it stay: test_old_name (src/b.rs:40)
```

- A name is found as a whole word: `old_name` is not found in `test_old_name`, but in `a.old_name`,
  `old_name-x` and `$old_name`. Upper and lower case count.
- It goes by the text, not by the meaning. Comments, strings and other things of the same name change,
  too. Give only the paths where the name means one thing.
- Name files, or directories for all files in them, also hidden ones. `src tests @lib/src` renames in
  two repositories at once. Files that git ignores, `.git`,
  `.jj` and symbolic links in directories are left out.
- To change part of a word, use `aed replace`. To rename a file, use `mv` or `git mv`.
- With `--preview`, line numbers and new lines are shown, up to `--max-chars`, and the rest is in the
  file after `full diff:`.
- `aed undo` takes the same paths as the rename.
- Exit code 1 means that the word is nowhere, and lists longer words with it.

## Lines that start with check

- `'new_name' was there before`: the new name was taken in these places. Look whether they clash.
- `longer words with it stay`: such as names of tests. Rename them as well if they should follow.
- `names of files stay`: files whose names have the old name in them.
- Files that were left out, with the reason: lock files and generated files, which
  `--allow-generated` includes, binary files, and `.env` files, which are never read.

## Arguments and options

{{options}}
