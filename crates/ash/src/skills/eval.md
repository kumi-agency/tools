# ash eval

```sh
ash eval 'return (await ash.run("git status --short", { cwd: "api" })).stdout'
```

For several lines, use a heredoc with quotes around `EOF`, or `-f script.js`:

```text
ash eval - <<'EOF'
const dirs = ['api', 'web'];
console.log(await Promise.all(dirs.map(cwd => ash.run(['cargo', 'test'], { cwd }))));
EOF
```

What the script returns is printed as JSON, or else what it has written with `console.log`, which shows a result of
`ash.run` in short: its number, directory and exit code, the last line, and if it failed, the tests and errors. There
is only JavaScript, with `await`, and the object `ash`: no `require`, `import`, `fetch` or `setTimeout`.
In all directories that have a name:

```js
const all = await Promise.all(ash.slots().map(({ name }) =>
  ash.run('git status --short', { slot: name })));
return all.filter(r => r.code || r.stdout).map(r => [r.slot, r.code, r.stdout]);
```

## Functions

- `await ash.run(command, { input, cwd, slot, env, envFile, timeoutMs, detachAfterMs })` runs a
  command and returns `{ code, mismatch, stdout, stderr, errors, moreErrors, failedTests, reasons, status, signal,
  durationMs, truncated, dir, slot, run, jobId, logPath, notes }`, and `ok`, `lines`, which are those of `stdout`, and
  `json`, which is `stdout` parsed. These three are not in what is returned. `mismatch` is `null`, or what
  speaks against exit code 0: `'1 test failed'`, and `code` is 1, or `'0 tests ran'`.
- `await ash.symbols(paths, { glob, match, hidden, noIgnore, cwd, slot })`, `ash.search(pattern, paths, ...)`,
  `ash.files(paths, ...)` and `ash.read(file)` look through code, and `ash.edit` and `ash.write` change the files that
  `--edit` names: `ash skills code`.
- `await ash.ard(args, { input, cwd, slot, timeoutMs })` and `await ash.aed(args, ...)` run these
  programs and return the `data` of their answer.
- `await ash.start(name, command, { input, cwd, slot, env, envFile, waitPort, waitHttp, waitPattern,
  waitTimeoutMs, keep })` starts a server or the like and returns `{ name, run, pid, status, code,
  dir, slot, command, durationMs, logPath }`, once it is ready if there is a condition.
- `await ash.wait(job, { timeoutMs })` waits for a job and returns the same as `ash.run`. After
  that time, `status` is `'running'` and `code` is `null`.
- `await ash.stop(job)` ends a job, and returns the same as `ash.start`.
- `await ash.status(job)` returns that too, or `null` if there is none. Without a job, it is an array
  of all.
- `await ash.log(job, 50)` returns the log, here its last 50 lines.
- `ash.slots()` returns the names of `ash bind` as `[{ name, dir, envNames, envFiles }]`.

`job` is a name or the number of a run. `status` is `'running'`, `'exited'`, `'signaled'`, `'timeout'`,
`'stopped'`, `'detached'`, `'spawn_error'`, `'output_limit'` or `'lost'`.

## Commands

- `['git', 'status']` is a program with its arguments.
- `'cargo build && cargo test'` is a command line, as after `ash run`.
- `{ shell: 'echo $HOME' }` goes to the shell.
- On another machine: `ash.run('arc run -n NODE -C DIR -- cargo test')`. Its result has the exit code and errors, too.
- `cwd` counts from where you call `ash`, or is as `@api/src`. `slot` is a name of `ash bind`.
  Without them, that of `-C`, `-s` or `ash use`.
- A command that fails is a result with its `code`, and no exception: 124 is a time limit, 127 an
  unknown program. A wrong call throws, and so does a job that ends or is not ready in time. The
  error has a `code` and often a `logPath`.
- `stdout` and `stderr` are the last megabyte of each, without colours. `ash log RUN` has all of
  it. A job of `ash.start` has both in `stdout`.
- `failedTests` has every failed test that the log names, as `{ name, file, line, logLine }`.
- `errors` has the lines that look like errors, 50 at most, as `{ text, logLine, file, line,
  column }`. `moreErrors` counts the others. In both, `file` is `null` unless it is sure, so use
  `errors.filter(e => e.file)`. Only `code` tells whether it succeeded. `logLine` is for `ash
  log RUN:LINE`.
- `reasons` has why tests of Gradle or Maven failed, as `{ test, logLine, text }`.
- Values from files with variables reach the script, but are `***` in what it returns or prints.
- `input` is text that the command reads. There is no other: a heredoc after `ash eval` is the script. It is not kept with the run, but the script is, with what stands in it.
- With `detachAfterMs`, a command that takes longer goes on in the background: `status` is
  `'detached'` and `jobId` its name.

## Change a script and go on

Every script is kept, with the results of its calls. If one fails, or does not print what you need, do not write it
again:

```text
ash eval 3 --fix 'r.failures' 'r.failedTests'     # change the text in script 3 and go on
ash eval --fix 'slice(0, 5)' 'slice(0, 20)' --fix 'src' 'lib'    # without a number: the last one from here
ash eval 3 --patch <<'AED'                        # the same with the edits of aed apply
ash eval 3 --resume --edit src                    # unchanged, with one more option
ash eval 3 --fresh                                # all of it again, also after --fix
ash eval -f check.js --resume                     # a script in a file, after you have changed it
```

- To go on means that the script runs from its first line, but a call of `ash.run`, `ash.ard`, `ash.aed` and those that
  look through code or change files is not made again if it had finished with the same arguments: its result is that of
  before. So no edit is made twice, and no long test runs twice. From the first call that is new, and from `ash.start`,
  `ash.wait` and `ash.stop` on, everything is done for real.
- Results of before can be out of date: after a change of files, take `--fresh`.
- After a time limit, `--resume --timeout 10m` goes on where it was.
- The options of before hold, and those that you give are added or win. With another `-C` or `-s`, all is new.
- Each of these is a new script with its own number. The last 50 are kept, next to the logs and as long as they.

## A server for a test

```js
const url = 'http://127.0.0.1:38472/';
await ash.start('test-srv', 'npm run dev -- --port 38472', { waitHttp: url });
return (await ash.run(['curl', '-s', '-w', '\\n%{http_code}', url])).stdout;
```

It ends with the script, however that ends, unless you add `keep: true`. For the first of several
jobs, use `Promise.race` with `ash.wait`.

## The end

- All commands that still run then are ended. Do not forget `await`.
- After `--timeout`, the script is ended with exit code 124. For long work, use `ash run`, or
  `detachAfterMs` and `ash.wait`.
- The exit code is 0 even if commands have failed. To fail, `throw new Error('...')`: 1 stands for
  any error in the script. 125 is `ash` itself.
- It is also 1 if a test, build or linter has failed and the script has not read `ok`, `code`, `errors` or `failedTests`,
  nor returned or printed the result. `stdout` alone is not enough.
- A line lists what failed unseen, also other commands of which nothing was used: `unchecked` with `--json`.
- If the script asks a result, symbol or match for something that it does not have, `ash` names that and what there is.
- Its values can take 64 MB, or what `ASH_JS_MEM_MB` says.
- A result longer than `--max-chars` is cut, and the path of a file with all of it is printed.
- Lines with `[ash]` go to standard error.

## Arguments and options

{{options}}
