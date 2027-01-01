# ash: code in scripts

What a script of `ash eval` can do with code, without `ard` and `aed` on a command line, though both have to be
installed.

## Questions about code

```js
const calls = await ash.search(/\bopen\(/, 'src', { glob: '*.rs' });
console.log(calls.filter(c => c.isCode && !c.symbol?.test));     // src/a.rs:41: let file = open(path)?;
const all = await ash.symbols('src');
const bare = all.filter(s => /\.unwrap\(\)/.test(s.code) && !s.above.includes('# Panics'));
return bare.map(s => [s.file, s.line, s.full]);
```

- `ash.symbols` returns every function, type and so on that `ard outline` finds in a file: `{ file, line, end, kind,
  name, full, signature, test }`. `full` is the name with that of its type, `Reader::open`, and `line` that of its
  signature. `test` is true in test files and modules. Each also has, without showing it:
  - `text`: whole lines, with the comments and attributes above, from line `start`. `above`: only these.
  - `code`: from the signature to the end, with spaces for comments and strings, and without the symbols inside it. So
    each piece of code belongs to one symbol, and what matches there is no comment.
  - `parent`: the symbol around it, or `null`.
- `ash.search` returns an object for every match: `{ file, line, text, match, in }`, where `text` is the line and `in`
  the full name of the innermost symbol around it. Each also has `symbol`, `groups` of the pattern, and `isCode`, which
  is false in comments and strings. The pattern is one of JavaScript, `/a|b/i` or `'a|b'`.
- `ash.files` returns `{ file, language, test }`, with `text`, `code`, `lines` and `symbols`.
- `ash.read('a.rs')` and `ash.read('a.rs:10-40')` return text. Line breaks are always `\n`.
- `paths` is a file, a directory or an array of them, else the current directory. `glob` is like that of `ard search`,
  one or several, and `match` takes only files that match it. `hidden` and `noIgnore` take more files.
- Nothing is cut short, but one call takes 32 MB of text at most.

## Change files

```text
ash eval --edit src --edit STATUS.json - <<'EOF'
await ash.edit('src/a.rs', 'limit: 10', 'limit: 20');
for (const f of await ash.files('src', { match: 'old_name' })) {
  await ash.edit(f.file, text => text.replace(/old_name\((\w+)\)/g, 'new_name($1, 0)'));
}
const test = await ash.run('cargo test');
await ash.write('STATUS.json', { ok: test.ok, failed: test.failedTests.map(t => t.name) });
console.log(test);
EOF
```

- `ash.edit(file, old, new)` needs the old text exactly once, as `aed replace`. `ash.edit(file, text => newText)` takes
  any function, also an async one. A function that changes nothing is no error, but is named at the end.
- `ash.write(file, value)` gives a file its whole content, new or not: text, or anything else as JSON.
- Both return `{ file, added, removed, diff, undo }`. At the end, `ash` names all changed files.
- For what `aed apply` can do, such as moving a function:
  ``ash.aed(['apply', 'src/a.rs'], { input: String.raw`...` })``. It returns `{ files: [{ path, diff }], undo }` and
  more. `String.raw` keeps backslashes.
- `--edit` names each file or directory that a script may change, once for each: `--edit a.rs --edit @lib/docs`. It
  counts from where you call `ash`, paths in the script from `-C`. Both take names of `ash bind`, `--edit` as they are
  when the script begins. It is no protection: `ash.run` can change any file.
- `ash.ard(['read', 'a.rs'])` and `ash.aed` take what stands after `ard` or `aed` on a command line. If an answer of
  `ard` was cut short, it has `truncated: true` and `next`: `ash.ard(data.next)` has more.
- What a tool reports as an error is thrown, with its `code` and `data`. After `aed` has failed, nothing was written,
  `error.data.problems` has every edit that did not fit, and `ash.aed(error.data.retry, { input })` takes only the
  correction.
- Changes stay if the script fails later. `aed undo` takes them back.

## Find, change, test

Often, that takes two calls, since you have to see the code first:

```js
const test = await ash.run(['cargo', 'test']);
const at = test.errors.find(e => e.file);
console.log(test);
if (at) console.log(await ash.read(`${at.file}:${Math.max(1, at.line - 15)}-${at.line + 15}`));
```

```text
ash eval --edit src/lib.rs - <<'EOF'
const { diff } = await ash.edit('src/lib.rs', 'n > max', 'n >= max');
console.log(diff, await ash.run(['cargo', 'test']));
EOF
```
