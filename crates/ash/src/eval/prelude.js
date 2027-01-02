(call, print, note, looked, here) => {
  const whole = (key, value) => (typeof value === 'string' ? value.toWellFormed() : value);
  const ask = (error, name, ...args) => call(name, JSON.stringify(args, whole), error);
  const send = (name, ...args) => ask(new Error(), name, ...args);
  const wrong = (error, message) => Object.assign(error, { message, code: 'usage' });

  const shaped = (what, value, members) => {
    const unknown = (target, key, receiver) => {
      if (typeof key === 'string' && !(key in target) && !['then', 'toJSON'].includes(key)) {
        note(`${what} has no \`${key}\`; it has ${[...new Set([...Object.keys(value), ...Object.keys(members)])]
          .filter((name) => name !== 'toString').join(', ')}`);
      }
      return Reflect.get(target, key, receiver);
    };
    const base = new Proxy(Object.prototype, { get: unknown });
    const shape = Object.create(base, Object.getOwnPropertyDescriptors(members));
    return Object.setPrototypeOf(value, shape);
  };
  const isShaped = (value) => typeof value === 'object' && value !== null && shownAs in value;
  const shownAs = Symbol('shown');

  const near = (dir) => {
    if (dir === here) return '';
    const rest = dir.startsWith(here) ? dir.slice(here.length) : '';
    return /^[\\/]/.test(rest) ? rest.slice(1) : dir;
  };
  const some = (list, most) =>
    list.length > most ? [...list.slice(0, most), `and ${list.length - most} more`] : list;
  const cut = (text, most = 300) => (text.length > most ? `${text.slice(0, most)}...` : text);
  const linesOf = (text) => (text.trimEnd() === '' ? [] : text.trimEnd().split('\n'));

  const brief = (run) => {
    const out = linesOf(run.stdout);
    const but = run.mismatch ? `exit 0, but ${run.mismatch}` : `exit ${run.code}`;
    const end = run.status === 'exited' ? but : run.status;
    const head = [`#${run.run}`, near(run.dir), end, cut(out.at(-1) ?? '')].filter(Boolean).join(' ');
    if (run.code === 0 || run.code === null) return head;
    const tests = [...new Set(run.failedTests.map((test) => test.name))];
    const errors = run.errors.filter((error) => error.file);
    const places = errors.map((error) => `${error.file}:${error.line} ${cut(error.text.trim())}`);
    const reasons = run.reasons.map((reason) => `${reason.test}: ${cut(reason.text)}`);
    const why = [...some(tests, 30), ...some(reasons, 10), ...some([...new Set(places)], 10)];
    const last = () => [...out.slice(0, -1), ...linesOf(run.stderr)].slice(-10).map((line) => cut(line));
    return [head, ...(why.length ? why : last())].join('\n  ');
  };
  const unread = ['code', 'mismatch', 'status', 'signal', 'errors', 'moreErrors', 'failedTests',
    'reasons', 'notes', 'stdout', 'stderr'];
  const noticed = (value) => {
    if (!value.code && !value.mismatch) return value;
    for (const key of unread.filter((key) => key in value)) {
      let own = value[key];
      Object.defineProperty(value, key, {
        get: () => {
          looked(value.run, key);
          return own;
        },
        set: (next) => { own = next; },
      });
    }
    return value;
  };
  const result = (value) =>
    shaped('a result of ash.run', noticed(value), {
      get mismatch() { return null; },
      get ok() { return this.code === 0; },
      get lines() { return linesOf(this.stdout); },
      get json() { return JSON.parse(this.stdout); },
      get [shownAs]() { return true; },
      toString() { return brief(this); },
    });

  const fileOf = (data) => {
    const { text, symbols: all } = data;
    const starts = [0];
    for (let at = text.indexOf('\n'); at >= 0; at = text.indexOf('\n', at + 1)) starts.push(at + 1);
    const between = (first, last) => text.slice(starts[first - 1], starts[last] ?? text.length);
    const lineAt = (at) => {
      let [low, high] = [0, starts.length];
      while (high - low > 1) {
        const middle = (low + high) >> 1;
        if (starts[middle] <= at) low = middle;
        else high = middle;
      }
      return low + 1;
    };
    let masked;
    const code = () => {
      if (masked !== undefined) return masked;
      const parts = [];
      let at = 0;
      for (const [start, end] of data.no_code) {
        parts.push(text.slice(at, start), text.slice(start, end).replace(/[^\n]/g, ' '));
        at = end;
      }
      return (masked = parts.join('') + text.slice(at));
    };
    const inner = new Map();
    all.forEach(({ parent, code }) => {
      if (parent === null) return;
      if (!inner.has(parent)) inner.set(parent, []);
      inner.get(parent).push(code);
    });
    const symbols = all.map((one, index) => {
      const [from, to] = one.code;
      const value = {
        file: data.path, line: one.line, end: one.end, kind: one.kind,
        name: one.name.split('::').at(-1), full: one.name, signature: one.signature, test: one.test,
      };
      return shaped('a function or type', value, {
        start: one.start,
        get parent() { return one.parent === null ? null : symbols[one.parent]; },
        get above() { return text.slice(starts[one.start - 1], from); },
        get text() { return between(one.start, one.end); },
        get code() {
          const parts = [];
          let at = from;
          for (const [start, end] of inner.get(index) ?? []) {
            parts.push(code().slice(at, start));
            at = Math.max(at, end);
          }
          return parts.join('') + code().slice(at, to);
        },
        get [shownAs]() { return true; },
        toString() { return `${this.file}:${this.line} ${this.full}`; },
      });
    });
    const symbolAt = (at) => {
      let [low, high] = [-1, all.length];
      while (high - low > 1) {
        const middle = (low + high) >> 1;
        const { start, code } = all[middle];
        if (Math.min(starts[start - 1], code[0]) <= at) low = middle;
        else high = middle;
      }
      const holds = ({ start, code }) =>
        at < code[1] && (at >= code[0] || lineAt(at) < lineAt(code[0]) && lineAt(at) >= start);
      for (let index = low; index >= 0; index -= 1) {
        if (holds(all[index])) return symbols[index];
        if (all[index].parent === null && all[index].code[1] <= at) return null;
      }
      return null;
    };
    const isCode = (at) => {
      let [low, high] = [-1, data.no_code.length];
      while (high - low > 1) {
        const middle = (low + high) >> 1;
        if (data.no_code[middle][0] <= at) low = middle;
        else high = middle;
      }
      return low < 0 || at >= data.no_code[low][1];
    };
    const value = { file: data.path, language: data.language, test: data.test };
    const file = shaped('a file', value, {
      text,
      symbols,
      get code() { return code(); },
      get lines() { return linesOf(text); },
      get [shownAs]() { return true; },
      toString() { return this.file; },
    });
    const search = function* (pattern) {
      for (const found of text.matchAll(pattern)) {
        const line = lineAt(found.index);
        const symbol = symbolAt(found.index);
        const hit = {
          file: data.path, line, text: between(line, line).trim(), match: found[0], in: symbol?.full ?? null,
        };
        yield shaped('a match', hit, {
          symbol,
          groups: [...found].slice(1),
          isCode: isCode(found.index),
          get [shownAs]() { return true; },
          toString() { return `${this.file}:${this.line}: ${cut(this.text)}`; },
        });
      }
    };
    return { file, search };
  };

  const mostSeen = 8e6;
  let seen = { files: new Map(), size: 0, isOff: false };
  const forget = (isOff = seen.isOff) => {
    seen = { files: new Map(), size: 0, isOff };
  };
  const acting = async (answer) => {
    forget();
    try {
      const value = await answer;
      forget(seen.isOff || value?.status === 'detached');
      return value;
    } catch (error) {
      forget();
      throw error;
    }
  };
  const spot = (path, { cwd, slot } = {}) => JSON.stringify([path, cwd, slot]);
  const read = async (error, path, options) => {
    const known = seen.files.get(spot(path, options));
    return known ?? (await files(error, path, options))[0];
  };

  const files = async (error, paths = '.', { glob, match, hidden, noIgnore, ...options } = {}) => {
    const list = (value) => (value === undefined ? [] : [value].flat());
    const source = match instanceof RegExp ? `(?${match.flags.replace(/[^ims]/g, '')}:${match.source})` : match;
    const args = [
      'parse', ...list(glob).flatMap((one) => ['-g', one]), ...list(source).flatMap((one) => ['-e', one]),
      ...(hidden ? ['--hidden'] : []), ...(noIgnore ? ['--no-ignore'] : []), '--', ...list(paths),
    ];
    const now = seen;
    const found = (await ask(error, 'ard', args, options)).files.map(fileOf);
    for (const one of now.isOff ? [] : found) {
      now.size += one.file.text.length;
      if (now.size < mostSeen) now.files.set(spot(one.file.file, options), one);
    }
    return found;
  };

  const busy = new Map();
  const inTurn = (file, work) => {
    const turn = (busy.get(file) ?? Promise.resolve()).then(work);
    busy.set(file, turn.catch(() => {}));
    return turn;
  };
  const changed = (data) => {
    const { path, added, removed, diff, outcome } = data.files[0];
    if (outcome === 'untouched') note(`ash.edit has left ${path} as it was`);
    return { file: path, added, removed, diff, undo: data.undo };
  };
  const written = async (error, file, text, options) =>
    changed(await acting(ask(error, 'aed', ['write', ...(text ? [] : ['--empty']), '--', file], { ...options, input: text })));

  globalThis.ash = Object.freeze({
    run: async (command, options) => result(await acting(send('run', command, options))),
    ard: async (command, options) => send('ard', command, options),
    aed: async (command, options) => acting(send('aed', command, options)),
    start: async (name, command, options) => {
      forget(true);
      return send('start', name, command, options);
    },
    wait: async (job, options) => result(await acting(send('wait', job, options))),
    stop: async (job) => acting(send('stop', job)),
    status: async (job) => send('status', job),
    log: async (job, tail) => send('log', job, tail),
    slots: () => call('slots', '[]', new Error()),
    files: async (paths, options) => (await files(new Error(), paths, options)).map(({ file }) => file),
    symbols: async (paths, options) =>
      (await files(new Error(), paths, options)).flatMap(({ file }) => file.symbols),
    search: async (pattern, paths, options) => {
      const error = new Error();
      const isPattern = pattern instanceof RegExp;
      if (!isPattern && typeof pattern !== 'string' || pattern === '') {
        throw wrong(error, "ash.search: the first argument is a pattern, such as /open|close/, then paths: 'src'");
      }
      const every = new RegExp(pattern, `${isPattern ? pattern.flags.replace(/[gy]/g, '') : 'm'}g`);
      const plain = /^\w+$/.test(every.source) && !every.ignoreCase ? { match: every.source } : {};
      const all = await files(error, paths, { ...plain, ...options });
      return all.flatMap(({ search }) => [...search(every)]);
    },
    read: async (place, options) => {
      const error = new Error();
      if (typeof place !== 'string') throw wrong(error, "ash.read: give a file, as 'a.rs' or 'a.rs:10-40'");
      const [, path, first, last = first] = /^(.+?)(?::(\d+)(?:-(\d+))?)?$/s.exec(place) ?? [, place];
      const { file } = await read(error, path, options);
      if (first === undefined) return file.text;
      return file.text.split('\n').slice(first - 1, last).join('\n');
    },
    edit: (file, change, ...rest) => {
      const error = new Error();
      return inTurn(file, async () => {
        if (typeof change === 'string' && typeof rest[0] === 'string') {
          const [next, options] = rest;
          return changed(await acting(ask(error, 'aed', ['replace', '--', change, next, file], options)));
        }
        if (typeof change !== 'function') {
          throw wrong(error, "ash.edit: use ash.edit(FILE, 'old', 'new') or ash.edit(FILE, text => newText)");
        }
        const [{ file: { text } }] = await files(error, file, rest[0]);
        const next = await change(text);
        if (typeof next !== 'string') {
          throw wrong(error, `ash.edit: the function for ${file} has to return the new text, not ${typeof next}`);
        }
        return written(error, file, next, rest[0]);
      });
    },
    write: (file, value, options) => {
      const error = new Error();
      const text = typeof value === 'string' ? value : JSON.stringify(value, null, 2);
      if (text === undefined) throw wrong(error, `ash.write: there is nothing to write to ${file}`);
      return inTurn(file, () => written(error, file, text, options));
    },
  });

  const show = (value) => {
    if (typeof value === 'string') return value;
    if (value instanceof Error || isShaped(value)) return String(value);
    if (value instanceof Map || value instanceof Set) value = [...value];
    if (Array.isArray(value) && value.length && value.every(isShaped)) return value.map(String).join('\n');
    try {
      return JSON.stringify(value) ?? String(value);
    } catch {
      return String(value);
    }
  };
  const log = (...values) => print(values.map(show).join(' ').toWellFormed());
  const nothing = () => {};
  globalThis.console = {
    log, info: log, warn: log, error: log, debug: log, trace: log, dir: log, table: log,
    group: log, groupCollapsed: log, groupEnd: nothing, time: nothing, timeEnd: nothing,
    assert: (condition, ...values) => {
      if (!condition) log('Assertion failed:', ...values);
    },
  };
}
