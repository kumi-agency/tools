# ard

Reads, searches and outlines code, documents, logs and history of git or jj, within a budget of characters.

```sh
ard outline                   # which files there are and what each defines; start here
ard outline src/a.rs          # what a file of code, Markdown, SQL, CSV, XML and so on holds
ard symbol open_file          # functions or types, wherever they are
ard symbol data.csv id=7 name price  # columns and rows of a CSV file
ard symbol src/a.rs:41:7 src/b.rs:9  # those around the places that an error names
ard search 'open|close' src   # where something is, here either word
ard search open_file -W       # the same with the functions around it, whole
ard search open -l -g '*.rs'  # only the files it is in; -c counts
ard search -rn open src -A 3  # options of grep and ripgrep work, too
ard read src/a.rs:10-40,80-95 src/b.rs src/c.rs:200-  # lines, at several places at once
ard read manual.pdf:3-5       # pages of a PDF; notebooks work, too
ard read out.log --log        # start, end and errors of a log
ard read HEAD~3:src/a.rs      # as it was in a commit; also outline, symbol and blame
ard diff                      # what changed in a git or jj repository
ard log src/a.rs open_file    # commits that changed a file or a function
ard blame src/a.rs:10-40      # which commit each line is from
ard note add src/a.rs open_file "3 tries"  # keep a conclusion
ard note list                 # and whether its code has changed
ard bind web ../web           # a name for another repository: ard @web diff, @web/src/a.rs
```

- Take the outline of a long file first, then only the symbols you need.
- Output that was cut short ends with `next:` and the command for the rest. Run it as it stands.
- Exit code 1 means that nothing was found, and 3 that several symbols have the name.

`ard skills COMMAND` prints everything about one: `read`, `outline`, `symbol`, `search`, `diff`, `log`, `blame`,
`note`, `bind`, `unbind`, and `shims`, `exec` and `env`, which let `cat`, `sed` and `grep` answer like `ard`.
`ard skills rules` has what holds for all: the marks in the output, exit codes, JSON, options, and work with
the other tools.
