
`ash` runs builds, tests and servers, and cuts long output around the errors. Leave out `| tail` and `2>&1`: behind a
pipe, a failed test counts as passed.

```sh
ash run -- A=1 cargo test                      # variables here; a whole line: ash run 'make && make check'
ash run -C api -C web -- make test             # in several directories at once
ash again                                      # the last build or test, as in: aed apply … <<'AED' && ash again
ash log 12:22-240                              # what was left out of run 12
ash start srv --wait-port 3000 -- npm run dev  # a server, once it answers; ash stop srv
```

`ash eval` runs a script in JavaScript and shows only what it prints: one call for many runs that come down to a few
lines, or for a step that needs the result of the one before.

```sh
ash eval - <<'EOF'
const dirs = (await ash.run('ls packages')).stdout.trim().split('\n');
for (const r of await Promise.all(dirs.map(d => ash.run('make test', { cwd: `packages/${d}` })))) {
  console.log(r.dir, r.code, r.stdout.trim().split('\n').at(-1), ...r.failedTests.map(t => t.name));
  for (const e of r.errors.filter(e => e.file)) console.log(e.file, e.line, e.text);
}
EOF
```

There is no `require`, but `ash.ard(['read', 'a.py'])` and `ash.aed`. Servers and the rest: `ash skills eval`.

Name another repository first: `ash bind lib ../lib`. Then `@lib` or `@lib/a.py` is a path in `ard` and `aed`, and
`ash @lib -- CMD` runs there.
