import hashlib
import json
import os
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
    "long": (make_long, LONG, check_long),
}
