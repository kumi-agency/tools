
`ash` runs builds, tests and servers, and cuts long output around the errors. Leave out `| tail` and `2>&1`: behind a
pipe, a failed test counts as passed.

```sh
ash run -- A=1 cargo test                      # variables here; a whole line: ash run 'make && make check'
ash run -C api -C web -- make test             # in several directories at once
ash again                                      # the last build or test, as in: aed apply … <<'AED' && ash again
ash log 12:22-240                              # what was left out of run 12
ash start srv --wait-port 3000 -- npm run dev  # a server, once it answers; ash stop srv
```

`ash eval` runs a script in JavaScript and shows only what it prints: one call for many runs, for a question about the
code of many files, or for a step that needs the result of the one before.

```sh
ash eval - <<'EOF'
const dirs = (await ash.run('ls packages')).lines;
console.log(await Promise.all(dirs.map(d => ash.run('make test', { cwd: `packages/${d}` }))));
const all = await ash.symbols('packages');      // functions and types
console.log(all.filter(s => !s.test && s.end - s.line > 80));
EOF
ash eval --fix 'OLD' 'NEW'    # change that script and run it: finished calls are not made again
```

- `console.log` shows a result as directory, exit code and last line, and what failed: tests, errors with their places.
  It has `code`, `stdout`, `lines`, `json`, `failedTests` and `errors`, these with `name` or `text`, `file` and `line`.
- A symbol has `file`, `line`, that of its `signature`, `name`, `kind`, as `function` or `method`, `text`, `above`, its
  comments and attributes, and `code`, without comments, strings and functions in it. `ash.search(/x\(/, 'src')` finds
  matches, with `isCode` and `symbol`.
- `ash.edit('a.py', text => newText)` and `ash.write('b.json', value)` need `--edit FILE_OR_DIR` after `ash eval`.
- There is no `require`, but `ash.read('a.py')`, `ash.ard([...])` and `ash.aed([...])`. The rest: `ash skills eval`.

Name another repository first: `ash bind lib ../lib`. Then `@lib` or `@lib/a.py` is a path in `ard` and `aed`, and
`ash @lib -- CMD` runs there. A heredoc or pipe reaches it as usual.
