#!/usr/bin/env python3

import json
import os
import subprocess
import sys

from collect import version_of
from plan import USES
from set import download, fetch_released, make, version_of_set

SET = "tools"


def main():
    folder = sys.argv[1]
    ref, tool = os.environ["GITHUB_REF"], os.environ.get("TOOL")
    is_tag = ref.startswith("refs/tags/")
    if is_tag:
        tool, _, wanted = ref.removeprefix("refs/tags/").partition("-v")
    if tool not in [*USES, SET]:
        sys.exit(f"::error::There is no tool '{tool}'")
    version = version_of_set() if tool == SET else version_of(tool)
    if is_tag and wanted != version:
        sys.exit(f"::error::The tag is for {wanted}, but the repository has version {version}")
    if not is_tag and os.environ.get("PUBLISH") == "true" and ref != "refs/heads/main":
        sys.exit(f"::error::Only main can be published, not {ref}")
    notes = "ci/set.md" if tool == SET else f"crates/{tool}/release-notes/{version}.md"
    if not os.path.exists(notes) or not os.path.getsize(notes):
        sys.exit(f"::error::{notes} is missing")
    repository, commit = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
    path = f"repos/{repository}/actions/workflows/ci.yml/runs"
    path += f"?branch=main&status=success&head_sha={commit}"
    runs = json.loads(subprocess.check_output(["gh", "api", path], text=True))
    if not runs["total_count"]:
        sys.exit(f"::error::CI has not passed for {commit}")
    if tool == SET:
        fetch_released("released")
        make("released", folder)
    else:
        run = download(tool, folder)
        print(f"Tested in run {run['id']} as {run['head_sha']}")
    subprocess.check_call(["sha256sum", "-c", "SHA256SUMS"], cwd=folder)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write(f"tool={tool}\nversion={version}\n")


if __name__ == "__main__":
    main()
