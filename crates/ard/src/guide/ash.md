
`ash` runs builds, tests and servers. Leave out `| tail` and `2>&1`: long output is cut around the errors.

```sh
ash run -- cargo test             # or a whole line: ash run 'A=1 make && make check'
ash again                         # the last build or test, as in: aed apply … <<'AED' && ash again
ash log 12:22-240                 # what was left out of run 12
ash start srv -- npm run dev      # a server
ash handover                      # where the work stands: changes, last test, jobs; after a break or a compaction
```

For another directory, `ash bind lib ../lib` once. Then `ash @lib -- CMD`, and `@lib` or `@lib/a.py` as a path in
`ard` and `aed`.
