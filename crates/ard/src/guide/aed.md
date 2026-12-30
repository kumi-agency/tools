
`aed` edits files by exact text, all or nothing. You need not read or `grep` them first, and `aed undo` takes it back:

```sh
aed rename old_name new_name src   # whole words, in all files there
aed replace 'old' 'new' a.py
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
```
