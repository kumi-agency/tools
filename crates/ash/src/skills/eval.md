---
name: ash-eval
description: Runs a short JavaScript that starts commands, looks at their results and returns only what matters, with ash eval. Use it when you would otherwise need several calls and read long outputs in between, such as to run something in many projects and list the failures, to start a server, test against it and stop it, or to do one step only if another has failed. A script can also find the code of an error with ard, change files with aed and run the tests again.
---

# ash eval

```sh
ash eval 'return (await ash.run("git status --short", { cwd: "api" })).stdout'
```

For several lines, use a heredoc with quotes around `EOF`, or `-f script.js`:

```text
ash eval - <<'EOF'
const dirs = ['api', 'web'];
const all = await Promise.all(dirs.map(cwd => ash.run(['cargo', 'test'], { cwd })));
return all.map(r => [r.dir, r.code, r.failedTests, r.logPath]);
EOF
```

What the script returns is printed as JSON, or else what it has written with `console.log`. There
is only JavaScript itself, with `await`, and the object `ash`: no `require`, `import`, `fetch` or
`setTimeout`. In all directories that have a name:

```js
const all = await Promise.all(ash.slots().map(({ name }) =>
  ash.run('git status --short', { slot: name })));
return all.filter(r => r.code || r.stdout).map(r => [r.slot, r.code, r.stdout]);
```

## Functions

- `await ash.run(command, { input, cwd, slot, env, envFile, timeoutMs, detachAfterMs })` runs a
  command and returns `{ code, stdout, stderr, errors, moreErrors, failedTests, reasons, status, signal,
  durationMs, truncated, dir, slot, run, jobId, logPath, notes }`.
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
- `input` is text that the command reads. It is not kept.
- With `detachAfterMs`, a command that takes longer goes on in the background: `status` is
  `'detached'` and `jobId` its name.

## Find, change, test

Often, that takes two calls, since you have to see the code first:

```js
const test = await ash.run(['cargo', 'test']);
const at = test.errors.find(e => e.file);
if (!at) return { code: test.code, errors: test.errors, log: test.logPath };
const code = await ash.ard(['read', `${at.file}:${Math.max(1, at.line - 15)}-${at.line + 15}`]);
return { at, failedTests: test.failedTests, lines: code.lines.map(l => l.text) };
```

```text
ash eval --edit src/lib.rs - <<'EOF'
const edit = await ash.aed(['apply', 'src/lib.rs'], { input: String.raw`
@@ replace
n > max
@@ with
n >= max
` });
const { code, errors } = await ash.run(['cargo', 'test']);
return { code, errors, diffs: edit.files.map(f => f.diff) };
EOF
```

- The array has what stands after `ard` or `aed` on a command line, as in
  `ash.aed(['replace', 'old', 'new', '@lib/a.rs'])`.
- `--edit` names each file or directory that `ash.aed` may change, once for each: `--edit a.rs
  --edit @lib/docs`. It counts from where you call `ash`, paths in the script from `-C`. Both take
  names of `ash bind`, `--edit` as they are when the script begins. It is no protection: `ash.run`
  can change any file.
- `ard read` returns `{ path, lines: [{ n, text }] }`, or `{ files }` with several of these. `aed`
  returns `{ files: [{ path, diff }], undo }` and more.
- What a tool reports as an error is thrown, with its `code` and `data`. After `aed` has failed,
  nothing was written, `error.data.problems` has every edit that did not fit, and
  `ash.aed(error.data.retry, { input })` takes only the correction.
- If an answer was cut short, it has `truncated: true` and `next`: `ash.ard(data.next)` has more.
- `String.raw` keeps backslashes. For a backtick or `${`, call `aed` itself.
- Changes stay if the script fails later. `aed undo` takes them back.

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
- Its values can take 64 MB, or as many as `ASH_JS_MEM_MB` says.
- A result longer than `--max-chars` is cut, and the path of a file with all of it is printed.
- Lines that start with `[ash]` go to standard error.

## Arguments and options

{{options}}
