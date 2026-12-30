#!/usr/bin/env python3

import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TOOLS = ("aed", "aho", "arc", "ard", "ash")
TARGETS = (
    "aarch64-apple-darwin",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-musl",
)
MORE_TARGETS = {
    "aed": (
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "x86_64-unknown-linux-gnu",
    )
}
FINE = {
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MIT-0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}
OTHER_CHOICES = ("APACHE", "UNLICENSE", "COPYING", "COPYRIGHT")
LICENSE = re.compile(r"LICEN[SC]E|COPYING|COPYRIGHT|NOTICE", re.IGNORECASE)
NOT_BUILT = ("wasi-libc", "wasm-stdlib")
SAME_AS = {"alloc-stdlib": "alloc-no-stdlib", "rquickjs-core": "rquickjs"}
EXTRA = os.path.join(ROOT, "scripts", "licenses")

HEAD = """\
{tool} contains code of the projects below. Each license stands under the names of
those that it is for. scripts/notices.py writes this file.
"""


def cargo(*arguments):
    return subprocess.check_output(["cargo", *arguments, "--locked"], cwd=ROOT, text=True)


def folders():
    data = json.loads(cargo("metadata", "--format-version", "1"))
    return {
        (package["name"], package["version"]): os.path.dirname(package["manifest_path"])
        for package in data["packages"]
        if package["source"]
    }


def packages(tool, target):
    options = ["--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}|{l}"]
    for line in cargo("tree", "--package", tool, "--target", target, *options).splitlines():
        package, _, license = line.removesuffix(" (*)").partition("|")
        name, version = package.split()[:2]
        yield (name, version.removeprefix("v")), license


def is_fine(license):
    words = re.sub(r" WITH [\w.-]+", "", license.replace("/", " OR "))
    words = re.findall(r"[()]|[\w.-]+", words)
    known = {"(": "(", ")": ")", "OR": "or", "AND": "and"}
    return bool(words) and eval(" ".join(known.get(word, str(word in FINE)) for word in words))


def texts(folder):
    found = []
    for path, inner, names in os.walk(folder):
        inner[:] = sorted(name for name in inner if name not in NOT_BUILT)
        for name in sorted(names):
            if LICENSE.search(name) and not name.endswith((".rs", ".py", ".scm")):
                with open(os.path.join(path, name), encoding="utf-8") as file:
                    lines = [line.rstrip() for line in file.read().splitlines()]
                found.append((name.upper(), "\n".join(lines).strip("\n")))
    is_choice = lambda name: any(word in name for word in OTHER_CHOICES)
    first = [text for name, text in found if "LICEN" in name and not is_choice(name)]
    return first or [text for _, text in found]


def notices(tool, places):
    names, problems = {}, []
    for target in (*TARGETS, *MORE_TARGETS.get(tool, ())):
        for package, license in packages(tool, target):
            if package not in places or package[0] in names:
                continue
            if not is_fine(license):
                problems.append(f"{package[0]} has the license '{license}'")
            names[package[0]] = texts(places[package])
    for name in [*(name for name, found in names.items() if not found), "musl"]:
        path = os.path.join(EXTRA, f"{name}.txt")
        if os.path.exists(path):
            with open(path, encoding="utf-8") as file:
                names[name] = [file.read().strip("\n")]
    names["Rust standard library"] = names["libc"]
    for name, other in SAME_AS.items():
        if name in names:
            names[name] = names[other]
    problems += [f"{name} comes without a license" for name, found in names.items() if not found]
    users = {}
    for name in sorted(names, key=str.lower):
        for text in dict.fromkeys(names[name]):
            users.setdefault(text, []).append(name)
    line = "-" * 79
    parts = [f"{line}\n{', '.join(names)}\n{line}\n\n{text}\n" for text, names in users.items()]
    return "\n".join([HEAD.format(tool=tool), *parts]), problems


def main():
    arguments = sys.argv[1:]
    is_check = "--check" in arguments
    places, problems = folders(), []
    for tool in [name for name in arguments if name in TOOLS] or TOOLS:
        text, found = notices(tool, places)
        problems += [f"{tool}: {problem}" for problem in found]
        path = os.path.join(ROOT, "crates", tool, "THIRD-PARTY-LICENSES")
        if not is_check:
            with open(path, "w", encoding="utf-8") as file:
                file.write(text)
            continue
        old = None
        if os.path.exists(path):
            with open(path, encoding="utf-8") as file:
                old = file.read()
        if old != text:
            problems.append(f"crates/{tool}/THIRD-PARTY-LICENSES is out of date: run scripts/notices.py")
    if problems:
        sys.exit("\n".join(problems))


main()
