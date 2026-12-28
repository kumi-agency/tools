#!/usr/bin/env python3
import ast
import io
import re
import subprocess
import sys
import tokenize

SAMPLES = "crates/ard/tests/samples/"
HASH = (".sh", ".ps1", ".toml", ".yml", ".gitattributes", ".gitignore")
KEPT = ("#!", "#cloud-config", "# Created by 'ard shims'.")


def slashes(text, nests, quotes):
    at, end = 0, len(text)
    while at < end:
        two, one = text[at : at + 2], text[at]
        if two == "//":
            stop = text.find("\n", at)
            stop = end if stop < 0 else stop
            yield at, stop
            at = stop
        elif two == "/*":
            start, depth = at, 1
            at += 2
            while depth and at < end:
                if nests and text.startswith("/*", at):
                    depth, at = depth + 1, at + 2
                elif text.startswith("*/", at):
                    depth, at = depth - 1, at + 2
                else:
                    at += 1
            yield start, at
        elif one in quotes:
            triple = one * 3
            mark = triple if one == '"' and text.startswith(triple, at) and not nests else one
            at += len(mark)
            while at < end and not text.startswith(mark, at):
                at += 2 if text[at] == "\\" else 1
            at += len(mark)
        elif nests and (raw := RAW.match(text, at)):
            at = text.index('"' + raw[1], raw.end()) + 1 + len(raw[1])
        elif nests and (char := CHAR.match(text, at)):
            at = char.end()
        elif nests and (word := WORD.match(text, at)):
            at = word.end()
        else:
            at += 1


RAW = re.compile(r'(?:br|cr|r)(#*)"')
CHAR = re.compile(r"b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[^}]*\}|.)|[^\\'\n])'", re.DOTALL)
WORD = re.compile(r"\w+")


TRAILING = re.compile(r'((?:[^"\'#]|\S#|"[^"]*"|\'[^\']*\')*\S)\s+#\s.*')


def of_lines(text, mark):
    at = 0
    for line in text.split("\n"):
        start = line.lstrip()
        if start.startswith(mark) and not start.startswith(KEPT):
            yield at + len(line) - len(start), at + len(line)
        elif mark == "#" and (end := TRAILING.fullmatch(line)):
            yield at + end.end(1), at + len(line)
        at += len(line) + 1


def docstrings(text, starts):
    for node in ast.walk(ast.parse(text)):
        body = getattr(node, "body", None)
        if isinstance(body, list) and body and isinstance(body[0], ast.Expr):
            value = body[0].value
            if isinstance(value, ast.Constant) and isinstance(value.value, str):
                ends = (value.lineno, value.col_offset), (value.end_lineno, value.end_col_offset)
                yield tuple(starts[line - 1] + column for line, column in ends)


def of_python(text):
    starts = [0]
    for line in text.splitlines(keepends=True):
        starts.append(starts[-1] + len(line))
    found = list(docstrings(text, starts))
    for token in tokenize.generate_tokens(io.StringIO(text).readline):
        if token.type == tokenize.COMMENT and not token.string.startswith("#!"):
            found.append(tuple(starts[line - 1] + at for line, at in (token.start, token.end)))
    return sorted(found)


def comments(path, text):
    if path.endswith(".rs"):
        return slashes(text, True, '"')
    if path.endswith((".swift", ".js")):
        return slashes(text, False, "\"'`")
    if path.endswith(".py"):
        return of_python(text)
    if path.endswith(HASH):
        return of_lines(text, "#")
    if path.endswith(".scm"):
        return of_lines(text, ";")
    if path.endswith(".html"):
        return (match.span() for match in re.finditer(r"<!--.*?-->", text, re.DOTALL))
    return ()


def without(text, found):
    for start, end in reversed(found):
        line = text.rfind("\n", 0, start) + 1
        stop = text.find("\n", end)
        stop = len(text) if stop < 0 else stop
        before, after = text[line:start], text[end:stop]
        if before.strip() or after.strip():
            text = text[:line] + (before if after.strip() else before.rstrip()) + after + text[stop:]
        else:
            text = text[:line] + text[stop + 1 :]
    return text


def main():
    paths = subprocess.check_output(["git", "ls-files", "-z"], text=True).split("\0")
    count = 0
    for path in filter(None, paths):
        if path.startswith(SAMPLES):
            continue
        try:
            with open(path, encoding="utf-8", newline="") as file:
                text = file.read()
        except (UnicodeDecodeError, FileNotFoundError):
            continue
        found = list(comments(path, text))
        count += len(found)
        if sys.argv[1:] == ["--fix"] and found:
            with open(path, "w", encoding="utf-8", newline="") as file:
                file.write(without(text, found))
            continue
        for start, end in found:
            line = text.count("\n", 0, start) + 1
            print(f"{path}:{line}: {text[start:end].splitlines()[0][:80]}")
    if count and sys.argv[1:] != ["--fix"]:
        sys.exit(f"{count} comments")


main()
