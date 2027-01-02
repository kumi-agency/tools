#!/usr/bin/env python3

import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import zipfile

from collect import version_of
from plan import USES, tested

HERE = os.path.dirname(os.path.abspath(__file__))


def version_of_set():
    with open(os.path.join(HERE, "set.txt"), encoding="utf-8") as file:
        return file.read().strip()


def download(tool, folder):
    found = tested(tool)
    if not found:
        sys.exit(f"::error::There are no tested packages of {tool}")
    path = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/artifacts/{found[0]['id']}/zip"
    archive = zipfile.ZipFile(io.BytesIO(subprocess.check_output(["gh", "api", path])))
    archive.extractall(folder)
    return found[0]["workflow_run"]


def sums_of(folder, tool, version):
    with open(os.path.join(folder, tool, "SHA256SUMS"), encoding="utf-8") as sums:
        for line in sums:
            value, name = line.split()
            target = name.removeprefix(f"{tool}-{version}-").removesuffix(".tar.gz")
            if name == f"{tool}-{version}-{target}.tar.gz":
                yield f"{tool} {version} {target} {value}"


def make(source, goal):
    lines = [f"tools {version_of_set()}"]
    for tool in USES:
        found = list(sums_of(source, tool, version_of(tool)))
        if not found:
            sys.exit(f"::error::There are no packages of {tool}")
        lines += found
    os.makedirs(goal, exist_ok=True)
    text = "\n".join(lines) + "\n"
    print(text)
    with open(os.path.join(goal, "packages"), "w", encoding="utf-8", newline="\n") as packages:
        packages.write(text)
    shutil.copy(os.path.join(HERE, "../scripts/install.sh"), goal)
    with open(os.path.join(goal, "SHA256SUMS"), "w", encoding="utf-8", newline="\n") as sums:
        for name in ["install.sh", "packages"]:
            with open(os.path.join(goal, name), "rb") as file:
                sums.write(f"{hashlib.sha256(file.read()).hexdigest()}  {name}\n")


def fetch_released(folder):
    repository = os.environ["GITHUB_REPOSITORY"]
    for tool in USES:
        tag = f"{tool}-v{version_of(tool)}"
        command = ["gh", "release", "download", tag, "--repo", repository]
        command += ["--pattern", "SHA256SUMS", "--dir", os.path.join(folder, tool)]
        if subprocess.call(command):
            sys.exit(f"::error::{tag} is not released yet")


def main():
    kind, folder = sys.argv[1:]
    if kind == "tested":
        for tool in USES:
            download(tool, os.path.join(folder, tool))
    make(folder, os.path.join(folder, "set"))


if __name__ == "__main__":
    main()
