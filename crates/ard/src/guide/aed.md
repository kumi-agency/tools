
`aed` edits files by exact text, all or nothing. You need not read or `grep` them first, and `aed undo` takes it back:

```sh
aed rename old_name new_name src @lib/src   # whole words, also in another repository
aed apply a.py b.py <<'AED'
@@ file a.py
@@ replace
old text
@@ with
new text
@@ file b.py
@@ after
a line
@@ insert
new lines
AED
aed replace 'old' 'new' a.py
```

Also `@@ replace all`, `@@ delete`, `@@ create` with a new file, `@@ symbol NAME` with the new code of a function, and
`@@ move NAME to b.py`.
