
`ash` runs builds, tests and servers, and cuts long output around the errors. So leave out `| tail` and `2>&1`: behind a
pipe, a failed test counts as passed.

```sh
ash run -- cargo test          # or a line: ash run 'A=1 make && make check'
ash again                      # the last build or test: aed apply … <<'AED' && ash again
ash log 12:22-240              # what was left out of run 12, if needed
ash start srv -- npm run dev   # a server
ash handover                   # changes, last test, jobs; after a break or a compaction
```

Name another repository once, for all tools:

```sh
ash bind lib ../lib
aed rename old_name new_name . @lib   # or a path: @lib/a.py
ash run -C . -C @lib -- pytest -q     # in both; only there: ash @lib -- CMD
ard diff && ard @lib diff
```
