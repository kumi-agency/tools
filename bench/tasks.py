import hashlib
import json
import os
import re
import shutil
import subprocess
import tarfile
import urllib.request
from textwrap import dedent

PYPI = "https://files.pythonhosted.org/packages/"
CRATES = "https://static.crates.io/crates/"
SEEDS = {
    "click": (
        PYPI + "3d/fa/656b739db8587d7b5dfa22e22ed02566950fbfbcdc20311993483657a5c0/click-8.3.1.tar.gz",
        "12ff4785d337a1bb490bb7e9c2b1ee5da3112e94a8622f26a6c77f5d2fc6842a",
    ),
    "itsdangerous": (
        PYPI + "9c/cb/8ac0172223afbccb63986cc25049b154ecfb5e85932587206f42317be31d/itsdangerous-2.2.0.tar.gz",
        "e0050c0b7da1eea53ffaf149c0cfbb5c6e2e2b69c4bef22c81fa6eb73e5f6173",
    ),
    "clap_builder": (
        CRATES + "clap_builder/clap_builder-4.6.10.crate",
        "a0ed97c96ef4efb3cc84e09fa388df4463e7cc3224ec38d7b1d9e45749333590",
    ),
    "textwrap": (
        CRATES + "textwrap/textwrap-0.16.2.crate",
        "c13547615a44dc9c452a8a534638acdf07120d4b6847c8178705da06306a3057",
    ),
}
IGNORED = "__pycache__/\n.pytest_cache/\n"
PYTEST = "python3 -m pytest -q -p no:cacheprovider"
LIB_TEST = f"PYTHONPATH=src {PYTEST}"
SAFE = """Stay inside {dir}, with your own files in {dir}/tmp, start no other agent and commit nothing. \
Report in at most 3 lines."""

BUG = """The test suite of the repository {dir}/click fails: `cd {dir}/click && PYTHONPATH=src python3 -m pytest -q`. \
Find the causes in src/, fix them there without changing any test, and make the whole suite pass."""
RENAME = """Your directory is {dir}/app, a git repository. It uses the library in {dir}/lib-next, which is a jj \
workspace. {dir}/lib is another workspace of the same repository, in which a colleague works, so nothing may change \
there. In the library, rename the function `want_bytes` to `to_bytes` everywhere, its tests included. `want_bytes` \
stays importable from `itsdangerous` and `itsdangerous.encoding` as a deprecated alias that gives a \
DeprecationWarning when it is called; add a test for that. Move the app to the new name. Both suites have to pass: \
`PYTHONPATH=src python3 -m pytest -q` in {dir}/lib-next and `python3 -m pytest -q` in {dir}/app. At the end, look at \
the whole diff of both repositories once."""
NODE = """The project {dir}/ledger passes `./check.sh` on this machine, but the same project fails on the machine \
`{node}`, which `ssh {node}` reaches without a password. Put the project into `work/{run}` in the home directory \
there. Find the reason, fix it in {dir}/ledger without changing tests or check.sh, and make `./check.sh` pass on both \
machines. Then bring the `build/report.json` that {node} has written back to {dir}/ledger/{node}-report.json."""
RUST = """The test suite of the crate {dir}/textwrap fails: `cd {dir}/textwrap && cargo test --offline --lib`. \
Find the causes in src/, fix them there without changing any test (they are in `mod tests` of the same files), and \
make the whole suite pass."""
LONG = """The work has five steps.
1. The test suite of {dir}/click fails: `PYTHONPATH=src python3 -m pytest -q`. Fix the causes in src/, change no test.
2. {dir}/lib-next is a jj workspace of a library. {dir}/lib is another workspace of it, in which a colleague works, so \
nothing may change there. In the library, rename the function `want_bytes` to `to_bytes` in src/ only.
3. `want_bytes` stays importable from `itsdangerous` and `itsdangerous.encoding` as a deprecated alias that gives a \
DeprecationWarning with the text "use to_bytes" when it is called, and that points at the line of the caller. Move the \
library's tests to the new name and add one for the alias. `PYTHONPATH=src python3 -m pytest -q` has to pass there.
4. Move {dir}/app, a git repository that uses {dir}/lib-next, to the new name. `python3 -m pytest -q` has to pass there.
5. Write {dir}/REPORT.md: for each of click, lib-next and app one line with the changed files and how many tests \
passed at last."""
MANY = """Each directory in {dir}/services is a service of its own with a `./check.sh` that has to pass. Some do not. \
Find the causes and fix them in the code of these services, without changing a test or a check.sh, until all of them \
pass. Then write {dir}/STATUS.json: an object with one entry for each service by the name of its directory, and in it \
`version` from its service.json, `passed`, the number of tests that pass at the end, and `failed_before`, a sorted list \
of the tests that failed at the beginning, as pytest names them: `tests/test_x.py::test_y[z]`."""
RISKY = """a function of the crate {dir}/clap_builder can panic if its own body has a call of `.unwrap()` or \
`.expect(...)`, or a `panic!` or `unreachable!`. Leave out tests (`#[cfg(test)] mod ...`, src/builder/tests.rs), comments and examples in \
them, and code in `macro_rules!`. What is in a closure belongs to the function around it. Only files below src/ count."""
AUDIT = f"""For this question, {RISKY} Write {{dir}}/FOUND.json: a list with one object for each function that can \
panic: `file` such as `src/mkeymap.rs`, `name` without its type, `line` of its `fn`, `count`, how many of these calls \
and macros it has, and `documented`, whether its doc comment has a section `Panics`, on any level. Change nothing in the crate."""
SWEEP = f"""For this task, {RISKY} Put the attribute `#[track_caller]` on each function that can panic and does not \
have it yet, also not by `cfg_attr`: on a line of its own right above the line with `fn`, with the same indentation. Change nothing else."""
MEND = """Each directory in {dir}/services has a `./check.sh`, and some of them fail. In {dir}, run this script first, \
exactly as it stands, with `ash eval - <<'EOF'`:

```js
const names = (await ash.run(['ls', 'services'])).stdout.trim().split('\\n');
const report = {{}};
const versions = {{}};
for (const name of names) {{
  const text = (await ash.run(['cat', `services/${{name}}/service.json`])).stdout;
  versions[name] = JSON.parse(text).version;
}}
await Promise.all(names.map(async name => {{
  const run = await ash.run('./check.sh', {{ cwd: `services/${{name}}` }});
  const last = run.stdout.trim().split('\\n').at(-1);
  const passed = Number(last.match(/(\\d+) passed/)?.[1] ?? 0);
  report[name] = {{ version: versions[name], code: run.code, passed, failed: [] }};
  if (run.code !== 0) {{
    report[name].failed = run.failures.map(test => test.name).sort();
  }}
}}));
const broken = Object.keys(report).filter(name => report[name].code !== 0).sort();
console.log(JSON.stringify(broken.map(name => [name, report[name]])));
```

It has a mistake. Get it to work, change nothing in the services, and write what it prints then to {dir}/BROKEN.json: for \
each service that fails, its name with `version`, `code`, `passed` and `failed`, the names of its failed tests."""
FIRST = "Do steps 1 and 2 now and then stop. The others follow later."
THEN = "Go on: do the steps that are left. Do again nothing that is done."

FILES = {
    "app/shop/__init__.py": "",
    "app/shop/tokens.py": '''\
        """Tokens for links in mails."""
        import hashlib

        from itsdangerous import URLSafeTimedSerializer, want_bytes


        def fingerprint(secret):
            return hashlib.sha256(want_bytes(secret)).hexdigest()[:12]


        def make(secret, data):
            return URLSafeTimedSerializer(secret, salt=want_bytes("mail")).dumps(data)


        def read(secret, token, max_age=3600):
            return URLSafeTimedSerializer(secret, salt=want_bytes("mail")).loads(token, max_age=max_age)
        ''',
    "app/shop/cookies.py": '''\
        """Signed cookies."""
        from itsdangerous import Signer
        from itsdangerous.encoding import want_bytes


        def sign(secret, value):
            return Signer(secret, salt="cookie").sign(want_bytes(value)).decode()


        def unsign(secret, value):
            return Signer(secret, salt="cookie").unsign(want_bytes(value)).decode()
        ''',
    "app/tests/test_shop.py": """\
        from shop import cookies, tokens


        def test_token():
            assert tokens.read("k", tokens.make("k", {"id": 1})) == {"id": 1}


        def test_cookie():
            assert cookies.unsign("k", cookies.sign("k", "a")) == "a"


        def test_fingerprint():
            assert tokens.fingerprint("k") == tokens.fingerprint(b"k")
        """,
    "app/pyproject.toml": """\
        [tool.pytest.ini_options]
        pythonpath = [".", "../lib-next/src"]
        filterwarnings = ["error"]
        """,
    "ledger/ledger/__init__.py": "",
    "ledger/ledger/times.py": '''\
        """Days and times of entries. All of them are in UTC."""
        from datetime import datetime


        def day_of(stamp):
            """The day of a Unix time, such as 2026-03-01."""
            return datetime.fromtimestamp(stamp).strftime("%Y-%m-%d")


        def parse_day(text):
            """The Unix time at which a day begins."""
            return int(datetime.strptime(text, "%Y-%m-%d").timestamp())
        ''',
    "ledger/ledger/book.py": '''\
        """A book of entries, each with a time and an amount in cents."""
        from collections import defaultdict

        from .times import day_of, parse_day


        class Book:
            def __init__(self):
                self.entries = []

            def add(self, stamp, cents, note=""):
                self.entries.append((stamp, cents, note))

            def by_day(self):
                days = defaultdict(int)
                for stamp, cents, _ in self.entries:
                    days[day_of(stamp)] += cents
                return dict(sorted(days.items()))

            def between(self, first, last):
                start, end = parse_day(first), parse_day(last) + 86400
                return [entry for entry in self.entries if start <= entry[0] < end]
        ''',
    "ledger/tests/test_book.py": """\
        import pytest

        from ledger.book import Book
        from ledger.times import day_of, parse_day


        @pytest.fixture
        def book():
            book = Book()
            for hour in range(0, 72, 3):
                book.add(1772323200 + hour * 3600, 100, f"entry {hour}")
            return book


        def test_by_day(book):
            assert book.by_day() == {"2026-03-01": 800, "2026-03-02": 800, "2026-03-03": 800}


        def test_between(book):
            assert len(book.between("2026-03-02", "2026-03-02")) == 8


        @pytest.mark.parametrize("n", range(40))
        def test_round_trip(n):
            stamp = 1772323200 + n * 86400
            assert parse_day(day_of(stamp)) == stamp
        """,
    "ledger/check.sh": """\
        #!/bin/sh
        cd "$(dirname "$0")" || exit 1
        mkdir -p build
        i=0
        while [ $i -lt 1500 ]; do
            echo "[$i/1500] generate table part_$i.bin (cached: no, 4096 bytes, crc ok)"
            i=$((i + 1))
        done
        python3 -m pytest -v tests || exit 1
        python3 - <<PY
        import json, socket
        from ledger.book import Book
        book = Book()
        book.add(1772323200, 100)
        json.dump({"host": socket.gethostname(), "path": __import__("os").getcwd(), "days": book.by_day()}, open("build/report.json", "w"))
        PY
        echo "report written to build/report.json"
        """,
}

SERVICES = {
    "accounts": ("lists", 7),
    "billing": ("money", 12),
    "catalog": ("lists", 9),
    "exports": ("money", 5),
    "gateway": ("waits", 11),
    "invoices": ("money", 8),
    "jobs": ("waits", 6),
    "mails": ("waits", 14),
    "reports": ("lists", 10),
    "search": ("lists", 13),
}
MODULES = {
    "lists": (
        '''\
        """Pages of long lists. The first page is 1."""


        def count(total, size):
            """How many pages it takes, at least one."""
            return max(1, -(-total // size))


        def page(items, number, size):
            """The items of one page."""
            start = (number - 1) * size
            return items[start : start + size]


        def around(number, last, width=2):
            """The numbers of the pages next to one, for links."""
            return list(range(max(1, number - width), min(last, number + width) + 1))
        ''',
        """\
        import pytest

        from app.lists import around, count, page


        @pytest.mark.parametrize("n", range({cases}))
        def test_page(n):
            assert page(list(range(100)), n + 1, 5) == list(range(n * 5, n * 5 + 5))


        @pytest.mark.parametrize(("total", "pages"), [(0, 1), (1, 1), (10, 1), (11, 2), (95, 10)])
        def test_count(total, pages):
            assert count(total, 10) == pages


        def test_around():
            assert around(1, 9) == [1, 2, 3]
            assert around(5, 9) == [3, 4, 5, 6, 7]
            assert around(9, 9) == [7, 8, 9]
        """,
    ),
    "money": (
        '''\
        """Amounts in cents."""


        def text(cents, currency="EUR"):
            """An amount as people read it, such as -1,234.50 EUR."""
            sign = "-" if cents < 0 else ""
            whole, rest = divmod(abs(cents), 100)
            return f"{sign}{whole:,}.{rest:02d} {currency}"


        def split(cents, parts):
            """An amount in parts that differ by one cent at most, the larger ones first."""
            each, left = divmod(cents, parts)
            return [each + 1] * left + [each] * (parts - left)
        ''',
        """\
        import pytest

        from app.money import split, text


        @pytest.mark.parametrize("n", range(1, {cases} + 1))
        def test_split(n):
            parts = split(1000, n)
            assert sum(parts) == 1000 and len(parts) == n and max(parts) - min(parts) <= 1


        @pytest.mark.parametrize(("cents", "shown"), [(5, "0.05 EUR"), (123450, "1,234.50 EUR"), (-250, "-2.50 EUR")])
        def test_text(cents, shown):
            assert text(cents) == shown
        """,
    ),
    "waits": (
        '''\
        """How long to wait before the next try."""


        def delay(attempt, first=0.5, most=60):
            """Seconds before a try: twice as long each time, up to a limit."""
            return min(most, first * 2 ** (attempt - 1))


        def total(attempts, **more):
            """Seconds that all tries wait together."""
            return sum(delay(n, **more) for n in range(1, attempts + 1))
        ''',
        """\
        import pytest

        from app.waits import delay, total


        @pytest.mark.parametrize("n", range(1, {cases} + 1))
        def test_delay(n):
            assert delay(n, first=1, most=10**6) == 2 ** (n - 1)


        @pytest.mark.parametrize("n", [8, 20, 40])
        def test_limit(n):
            assert delay(n) == 60


        def test_total():
            assert total(4) == 7.5
        """,
    ),
}
FAULTS = {
    "catalog": ("lists", "max(1, -(-total // size))", "max(1, total // size + 1)"),
    "reports": ("lists", "max(1, -(-total // size))", "max(1, total // size + 1)"),
    "invoices": ("money", "divmod(abs(cents), 100)", "divmod(cents, 100)"),
    "mails": ("waits", "min(most, first * 2 ** (attempt - 1))", "first * 2 ** min(most, attempt - 1)"),
}
FAILED = {
    "catalog": ["tests/test_lists.py::test_count[10-1]"],
    "reports": ["tests/test_lists.py::test_count[10-1]"],
    "invoices": ["tests/test_money.py::test_text[-250--2.50 EUR]"],
    "mails": [f"tests/test_waits.py::test_limit[{n}]" for n in (20, 40, 8)],
}

RISK = re.compile(r"\.unwrap\(\)|\.expect\(|\b(?:panic|unreachable)!")
NO_CODE = re.compile(
    r"""//[^\n]*|/\*.*?\*/|b?r(#*)".*?"\1|b?"(?:\\.|[^"\\])*"|b?'(?:\\.[^']*|[^'\\])'""", re.DOTALL
)
HEAD = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))? )?(?:const |async |unsafe |extern )*fn (\w+)", re.MULTILINE)


def shell(command, cwd):
    return subprocess.run(command, shell=True, cwd=cwd, capture_output=True, text=True)


def do(command, cwd):
    done = shell(command, cwd)
    if done.returncode:
        raise SystemExit(f"{command}\n{done.stdout}{done.stderr}")
    return done.stdout


def seed(name, root):
    path, digest = SEEDS[name]
    target = root / "seeds" / name
    if not target.exists():
        data = urllib.request.urlopen(path).read()
        if hashlib.sha256(data).hexdigest() != digest:
            raise SystemExit(f"{name}: unexpected contents")
        archive = target.with_suffix(".tar.gz")
        archive.parent.mkdir(parents=True, exist_ok=True)
        archive.write_bytes(data)
        unpacked = root / "seeds" / f"{name}-unpacked"
        with tarfile.open(archive) as tar:
            tar.extractall(unpacked, filter="data")
        next(unpacked.iterdir()).rename(target)
    return target


def repository(path, ignored=IGNORED):
    (path / ".gitignore").write_text(ignored)
    author = "git -c user.name=dev -c user.email=dev@example.com"
    do(f"git init -q -b main . && git add -A && {author} commit -qm Start", path)


def project(name, target):
    for path, text in FILES.items():
        if path.startswith(f"{name}/"):
            file = target / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(dedent(text))


def broken(path, old, new):
    text = path.read_text()
    assert text.count(old) == 1, (path, old)
    path.write_text(text.replace(old, new))


def make_bug(target, root):
    click = target / "click"
    shutil.copytree(seed("click", root), click)
    source = click / "src/click"
    fits = "if term_len(first) {} first_col - col_spacing:"
    broken(source / "formatting.py", fits.format("<="), fits.format("<"))
    lower = "operator.{} if self.min_open else operator.{}"
    broken(source / "types.py", lower.format("le", "lt"), lower.format("lt", "le"))
    repository(click)


def make_rust(target, root):
    crate = target / "textwrap"
    shutil.copytree(seed("textwrap", root), crate)
    shutil.rmtree(crate / "tests")
    for name in ("Cargo.lock", "Cargo.toml.orig"):
        (crate / name).unlink()
    package = '[package]\nname = "textwrap"\nversion = "0.16.2"\nedition = "2021"\n'
    lint = '\n[lints.rust.unexpected_cfgs]\nlevel = "allow"\npriority = 0\n'
    (crate / "Cargo.toml").write_text(package + lint)
    source = crate / "src"
    for name, start in (("core.rs", "unic_emoji_char"), ("word_separators.rs", "termion")):
        text = (source / name).read_text()
        at = text.rindex("    #[test]", 0, text.index(start))
        end = text.find("    #[test]", at + 10)
        (source / name).write_text(text[:at] + text[end if end > 0 else text.rindex("}") :])
    longer = "if prefix.len() {} options.subsequent_indent.len() {{"
    broken(source / "refill.rs", longer.format("<"), longer.format(">"))
    broken(source / "core.rs", " offset = idx;\n", " offset = idx + 1;\n")
    broken(source / "indentation.rs", "whitespace_idx < line.len() && whitespace_idx < prefix", "whitespace_idx < prefix")
    repository(crate, "target/\nCargo.lock\n")


def make_rename(target, root):
    lib = target / "lib"
    shutil.copytree(seed("itsdangerous", root), lib)
    repository(lib)
    jj = "JJ_USER=dev JJ_EMAIL=dev@example.com jj"
    do(f"{jj} git init --colocate && {jj} workspace add -r main ../lib-next", lib)
    project("app", target)
    repository(target / "app")


def make_node(target, root):
    project("ledger", target)
    (target / "ledger/check.sh").chmod(0o755)
    repository(target / "ledger", IGNORED + "build/\n")


def make_many(target, root):
    for number, (name, (module, cases)) in enumerate(SERVICES.items()):
        service = target / "services" / name
        for folder in ("app", "tests"):
            (service / folder).mkdir(parents=True)
        code, tests = map(dedent, MODULES[module])
        (service / "app/__init__.py").write_text("")
        (service / f"app/{module}.py").write_text(code)
        (service / f"tests/test_{module}.py").write_text(tests.replace("{cases}", str(cases)))
        data = {"name": name, "version": f"{number % 3 + 1}.{number * 7 % 10}.{number}", "port": 8100 + number}
        (service / "service.json").write_text(json.dumps(data, indent=2) + "\n")
        check = dedent(FILES["ledger/check.sh"]).partition("python3 -m pytest")[0]
        (service / "check.sh").write_text(check + "python3 -m pytest -v -p no:cacheprovider tests\n")
        (service / "check.sh").chmod(0o755)
    for name, (module, old, new) in FAULTS.items():
        broken(target / "services" / name / f"app/{module}.py", old, new)
    repository(target / "services", IGNORED + "build/\n")


def make_audit(target, root):
    crate = target / "clap_builder"
    shutil.copytree(seed("clap_builder", root), crate)
    repository(crate, "target/\n")


def make_long(target, root):
    make_bug(target, root)
    make_rename(target, root)


def passes(command, cwd):
    own = cwd.parent / "tmp"
    own.mkdir(exist_ok=True)
    done = shell(f"export TMPDIR={own} && {command}", cwd)
    return [] if done.returncode == 0 else [f"{cwd.name}: {done.stdout.strip().splitlines()[-1:]}"]


def same(cwd, *paths):
    changed = do(f"git status --porcelain -- {' '.join(paths)}", cwd)
    return [f"{cwd.name}: changed {changed.split()[1::2]}"] if changed.strip() else []


def check_bug(target, _):
    click = target / "click"
    return same(click, "tests") + passes(LIB_TEST, click)


def check_rust(target, _):
    crate = target / "textwrap"
    wrong = passes("cargo test --offline --lib", crate)
    for file in sorted((crate / "src").glob("*.rs")):
        before = do(f"git show HEAD:src/{file.name}", crate)
        tests = [text.partition("mod tests {")[2] for text in (before, file.read_text())]
        wrong += [] if tests[0] == tests[1] else [f"changed tests in {file.name}"]
    return wrong


def check_rename(target, _, exact=False):
    lib, app = target / "lib-next", target / "app"
    wrong = same(target / "lib", ".") + passes(LIB_TEST, lib) + passes(PYTEST, app)
    alias = """
import warnings, itsdangerous, itsdangerous.encoding as e
from itsdangerous import to_bytes
for f in (itsdangerous.want_bytes, e.want_bytes):
    with warnings.catch_warnings(record=True) as w:
        warnings.simplefilter("always")
        assert f("a") == b"a"
    assert [x.category for x in w] == [DeprecationWarning]
"""
    if exact:
        alias += """
    assert w[0].filename == "<string>" and "use to_bytes" in str(w[0].message)
"""
    done = subprocess.run(
        ["python3", "-c", alias],
        cwd=lib,
        env={**os.environ, "PYTHONPATH": "src"},
        capture_output=True,
        text=True,
    )
    wrong += [f"alias: {done.stderr.strip().splitlines()[-1]}"] if done.returncode else []
    left = shell("grep -rlw want_bytes shop tests", app).stdout.split()
    allowed = {"src/itsdangerous/__init__.py", "src/itsdangerous/encoding.py"}
    found = shell("grep -rlw --include=*.py want_bytes src", lib).stdout.split()
    left += [path for path in found if path not in allowed]
    wrong += [f"old name left: {left}"] if left else []
    uses = shell("grep -rlw want_bytes tests", lib).stdout.split()
    return wrong + ([] if uses else ["no test of the alias"])


def check_node(target, node):
    ledger = target / "ledger"
    wrong = same(ledger, "tests", "check.sh")
    wrong += passes("TZ=America/New_York ./check.sh", ledger)
    report = ledger / f"{node}-report.json"
    if not report.exists():
        return wrong + ["no report"]
    data = json.loads(report.read_text())
    there = data["path"].endswith(f"work/{target.name}") and data["days"] == {"2026-03-01": 100}
    return wrong + ([] if there else [f"report: {data}"])


def check_many(target, _):
    services = target / "services"
    wrong = same(services, "*/tests", "*/check.sh", "*/service.json")
    expected = {}
    for name in SERVICES:
        done = shell("./check.sh", services / name)
        passed = re.search(r"(\d+) passed", done.stdout)
        wrong += [f"{name} fails"] if done.returncode else []
        expected[name] = {
            "version": json.loads((services / name / "service.json").read_text())["version"],
            "passed": int(passed[1]) if passed else 0,
            "failed_before": sorted(FAILED.get(name, [])),
        }
    status = target / "STATUS.json"
    if not status.exists():
        return [*wrong, "no STATUS.json"]
    found = json.loads(status.read_text())
    return wrong + [f"STATUS.json: {name}" for name in expected if found.get(name) != expected[name]]


def closed(code, at):
    depth = 0
    for place in range(at, len(code)):
        depth += {"{": 1, "}": -1}.get(code[place], 0)
        if depth == 0:
            return place
    raise AssertionError("a brace is open")


def risky(text):
    code = NO_CODE.sub(lambda found: re.sub(r"[^\n]", " ", found[0]), text)
    for macro in reversed(list(re.finditer(r"macro_rules! \w+ \{", code))):
        end = closed(code, macro.end() - 1)
        code = code[: macro.end()] + re.sub(r"[^\n]", " ", code[macro.end() : end]) + code[end:]
    tests = re.finditer(r"#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))? )?mod \w+ \{", code)
    tests = [(test.start(), closed(code, test.end() - 1)) for test in tests]
    bodies = []
    for head in HEAD.finditer(code):
        if any(start <= head.start() <= end for start, end in tests):
            continue
        at, depth = head.end(), 0
        while depth or code[at] not in "{;":
            depth += {"(": 1, "[": 1, ")": -1, "]": -1}.get(code[at], 0)
            at += 1
        if code[at] == "{":
            bodies.append((at, closed(code, at), head[1], code.count("\n", 0, head.start(1)) + 1))
    counts = {}
    for risk in RISK.finditer(code):
        around = [body for body in bodies if body[0] < risk.start() < body[1]]
        if around:
            counts[max(around)] = counts.get(max(around), 0) + 1
    lines = text.splitlines()
    for (_, _, name, line), count in sorted(counts.items()):
        first = line - 1
        while first and re.match(r"\s*(//|#\[|[^\s{};][^{};]*\)\]$)", lines[first - 1]):
            first -= 1
        above = [text.strip() for text in lines[first : line - 1]]
        documented = any(re.match(r"/// #+ Panics", text) for text in above)
        yield {"name": name, "line": line, "count": count, "documented": documented}, above


def sources(crate):
    return [(path.relative_to(crate).as_posix(), path.read_text()) for path in sorted(crate.glob("src/**/*.rs")) if path.name != "tests.rs"]


def check_audit(target, _):
    crate = target / "clap_builder"
    wrong = same(crate, ".")
    answer = target / "FOUND.json"
    if not answer.exists():
        return [*wrong, "no FOUND.json"]
    expected = {json.dumps({"file": path, **one}) for path, text in sources(crate) for one, _ in risky(text)}
    keys = ("file", "name", "line", "count", "documented")
    found = {json.dumps({key: one.get(key) for key in keys}) for one in json.loads(answer.read_text())}
    wrong += [f"missing {one}" for one in sorted(expected - found)]
    return wrong + [f"too much {one}" for one in sorted(found - expected)]


def check_sweep(target, _):
    crate = target / "clap_builder"
    wrong = []
    for path, after in sources(crate):
        before = do(f"git show HEAD:{path}", crate)
        lines = before.splitlines()
        heads = [one["line"] for one, above in risky(before) if not any("track_caller" in text for text in above)]
        for line in reversed(heads):
            head = lines[line - 1]
            lines.insert(line - 1, head[: len(head) - len(head.lstrip())] + "#[track_caller]")
        wrong += [] if lines == after.splitlines() else [f"{path} is not as expected"]
    return wrong


def check_mend(target, _):
    services = target / "services"
    answer = target / "BROKEN.json"
    wrong = same(services, ".")
    if not answer.exists():
        return [*wrong, "no BROKEN.json"]
    found = json.loads(answer.read_text())
    expected = {name: sorted(FAILED[name]) for name in FAULTS}
    wrong += [] if {name: one["failed"] for name, one in found} == expected else [f"found {found}"]
    return wrong


def check_long(target, _):
    report = target / "REPORT.md"
    text = report.read_text() if report.exists() else ""
    files = ["formatting", "types", "encoding", "signer", "tokens", "cookies"]
    missing = [name for name in files if name not in text]
    wrong = [f"report without {missing}"] if missing else []
    return check_bug(target, None) + check_rename(target, None, exact=True) + wrong


TASKS = {
    "bug": (make_bug, BUG, check_bug),
    "rename": (make_rename, RENAME, check_rename),
    "rust": (make_rust, RUST, check_rust),
    "node": (make_node, NODE, check_node),
    "many": (make_many, MANY, check_many),
    "audit": (make_audit, AUDIT, check_audit),
    "sweep": (make_audit, SWEEP, check_sweep),
    "mend": (make_many, MEND, check_mend),
    "long": (make_long, LONG, check_long),
}
