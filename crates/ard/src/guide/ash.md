
`ash` runs builds, tests and servers, and cuts long output around the errors. Leave out `| tail` and `2>&1`: behind a
pipe, a failed test counts as passed.

```sh
ash run -- cargo test             # or a whole line: ash run 'A=1 make && make check'
ash again                         # the last build or test, as in: aed apply … <<'AED' && ash again
ash log 12:22-240                 # what was left out of run 12
ash start srv -- npm run dev      # a server
ash handover                      # changes, last test, jobs; after a break or a compaction
```

Name another repository first: `ash bind lib ../lib`. Then `@lib` or `@lib/a.py` is a path in `ard` and `aed`, and
`ash @lib -- CMD` runs there.
