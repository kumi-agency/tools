## With the other tools, if they are installed

- Read code and history with `ard`, change files with `aed`, build and test with `ash`, and on another machine with
  `arc`.
- Call each by itself, not through `ash run`, and do not pipe a build or test into `ard`: `ash` keeps the exit code
  and the whole log.
- After a change, test in the same call: `aed apply FILE <<'AED' && ash again`, or on a node
  `arc push . NODE:DIR && arc run -n NODE -C DIR -- cargo test`.
- What one prints, the others take as it is: `ard symbol` the places in an error and the names of failed tests of
  pytest, and `aed` the paths that `ard` prints.
- `ash bind lib ../lib` gives a name to another repository. Then `@lib/a.py` is a path for `ard` and `aed`, and
  `arc push @lib NODE:DIR` sends it. `ard @lib diff` and `ash @lib -- CMD` work there.
- `aho` shows where all of it stands, and `aho add` keeps what would have to be found out again.
- All five share the session, so set ASH_SESSION rather than `--session`.
