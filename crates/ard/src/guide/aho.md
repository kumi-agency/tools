
`aho` keeps what no file says, also over a compaction, and shows where the work stands:

```sh
aho                                   # after a break: entries, notes, changes, last test, jobs
aho add next 'the docs, then test'    # also: rule, decision, failed; done: aho done 1
aho add note a.py NAME 'the reason'   # about code; it tells when that has changed
aho add decision 'x works' --run 12   # refused if run 12 has failed
```
