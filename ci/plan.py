#!/usr/bin/env python3

import hashlib
import json
import os
import subprocess
import sys

USES = {
    "ard": ["ard"],
    "aed": ["aed", "ard"],
    "ash": ["ash", "ard", "aed"],
    "arc": ["arc", "ard", "ash"],
    "aho": ["aho", "ard", "aed", "ash"],
}
SHARED = [
    ".cargo",
    ".github/workflows/ci.yml",
    "Cargo.lock",
    "Cargo.toml",
    "LICENSE",
    "ci",
    "scripts",
]
LINUX = [
    {"os": "ubuntu-latest", "target": "x86_64-unknown-linux-musl", "tests": True},
    {"os": "ubuntu-24.04-arm", "target": "aarch64-unknown-linux-musl", "tests": False},
]
WINDOWS = [{"os": "windows-latest", "target": "x86_64-pc-windows-msvc", "tests": True}]
MORE = {
    "aed": [
        {"os": "ubuntu-latest", "target": "x86_64-unknown-linux-gnu", "tests": False},
        {"os": "ubuntu-26.04-arm", "target": "aarch64-unknown-linux-gnu", "tests": False},
    ]
}
MAC = [{"target": "aarch64-apple-darwin", "tests": True}]
MORE_MAC = {"aed": [{"target": "x86_64-apple-darwin", "tests": False}]}


def macs(tool):
    return MAC + MORE_MAC.get(tool, [])


def tree(path):
    return subprocess.check_output(["git", "rev-parse", f"HEAD:{path}"], text=True).strip()


def key(tool):
    paths = [f"crates/{one}" for one in USES[tool]] + SHARED
    parts = [f"{path} {tree(path)}" for path in paths]
    return hashlib.sha256("\n".join(parts).encode()).hexdigest()[:20]


def tested(tool):
    repository = os.environ["GITHUB_REPOSITORY"]
    path = f"repos/{repository}/actions/artifacts?per_page=100&name={tool}-tested-{key(tool)}"
    found = json.loads(subprocess.check_output(["gh", "api", path], text=True))["artifacts"]
    own = int(os.environ["GITHUB_REPOSITORY_ID"])
    return [
        one
        for one in found
        if not one["expired"] and one["workflow_run"]["head_repository_id"] == own
    ]


def main():
    wanted = sys.argv[1:]
    unknown = [tool for tool in wanted if tool not in USES]
    if unknown:
        sys.exit(f"no such tool: {', '.join(unknown)}")
    tools = [tool for tool in USES if tool in wanted or not tested(tool)]
    places = {tool: LINUX + WINDOWS + MORE.get(tool, []) for tool in tools}
    jobs = [{"tool": tool, **place} for tool in tools for place in places[tool]]
    builds = [{"tool": tool, **place} for tool in tools for place in macs(tool)]
    print(f"tools={json.dumps(tools)}")
    print(f"jobs={json.dumps(jobs)}")
    print(f"macs={json.dumps(builds)}")
    print(f"keys={json.dumps({tool: key(tool) for tool in USES})}")


if __name__ == "__main__":
    main()
