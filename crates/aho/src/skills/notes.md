# aho notes

```sh
aho notes                     # notes of this session, and whether they are outdated
aho notes src/a.rs            # only those about a file or a directory
aho show n1                   # what has changed since then
aho add --replace n1 '5 times at most'
```

## What the states mean

- `same`: the text is as it was, and at the same lines.
- `moved`: the text is as it was, at other lines, which are given.
- `changed`: the text is not as it was, so the note is outdated. This is also said if the
  same text is in several places and nothing tells which one was meant.
- `missing`: the file or the symbol is gone.

A note about a whole file says `the file has changed since`, and is not outdated by that.

After the state, a note can have a doubt, and then it comes first: `an edit of a.py was not written (aed retry ID)`, or
`code changed since run 12: a.py`. `aho skills rules` tells when.

**`same` and `moved` only say that this text has not changed.** They do not say that the
conclusion still holds: a function that the code calls may have changed. If it depends on
more than the text, make a note about that place, too, or look again.

- Notes that still fit come first, then the outdated ones, each with the command that shows the changes. `next:`
  prints more.
- Outdated: `aho show` it, then replace it with what is true now, or `aho rm` it.
- To take over from others: `aho notes --session A --session B`.
- `aho notes --root ../other` checks the notes in another worktree of the repository, also
  if the one that they are from is gone.

## Arguments and options

{{options}}
