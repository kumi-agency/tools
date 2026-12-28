#!/usr/bin/env python3

import hashlib
import json
import os
import shutil
import subprocess
import sys

from plan import LINUX, MORE, WINDOWS

MACS = {"aed": ["aarch64-apple-darwin", "x86_64-apple-darwin"]}


def version_of(tool):
    command = ["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"]
    data = json.loads(subprocess.check_output(command))
    return next(one["version"] for one in data["packages"] if one["name"] == tool)


def main():
    tool, source, goal = sys.argv[1:]
    targets = [place["target"] for place in LINUX + WINDOWS + MORE.get(tool, [])]
    targets += MACS.get(tool, ["aarch64-apple-darwin"])
    version = version_of(tool)
    expected = [
        f"{tool}-{version}-{target}.{'zip' if 'windows' in target else 'tar.gz'}"
        for target in sorted(targets)
    ]
    if tool == "arc":
        expected += [f"{tool}-{version}-{place['target']}.tar.gz" for place in WINDOWS]
    found = sorted(name for name in os.listdir(source) if name.startswith(f"{tool}-"))
    if found != sorted(expected):
        sys.exit(f"expected {sorted(expected)}\nfound    {found}")
    os.makedirs(goal)
    with open(os.path.join(goal, "SHA256SUMS"), "w", encoding="utf-8", newline="\n") as sums:
        for name in expected:
            shutil.copy(os.path.join(source, name), goal)
            with open(os.path.join(goal, name), "rb") as file:
                line = f"{hashlib.sha256(file.read()).hexdigest()}  {name}"
            print(line)
            sums.write(line + "\n")


if __name__ == "__main__":
    main()
