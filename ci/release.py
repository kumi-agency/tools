#!/usr/bin/env python3

import io
import json
import os
import subprocess
import sys
import zipfile

from collect import version_of
from plan import USES, tested


def main():
    folder = sys.argv[1]
    ref, tool = os.environ["GITHUB_REF"], os.environ.get("TOOL")
    is_tag = ref.startswith("refs/tags/")
    if is_tag:
        tool, _, wanted = ref.removeprefix("refs/tags/").partition("-v")
    if tool not in USES:
        sys.exit(f"::error::There is no tool '{tool}'")
    version = version_of(tool)
    if is_tag and wanted != version:
        sys.exit(f"::error::The tag is for {wanted}, but Cargo.toml has version {version}")
    if not is_tag and os.environ.get("PUBLISH") == "true" and ref != "refs/heads/main":
        sys.exit(f"::error::Only main can be published, not {ref}")
    notes = f"crates/{tool}/release-notes/{version}.md"
    if not os.path.exists(notes) or not os.path.getsize(notes):
        sys.exit(f"::error::{notes} is missing")
    repository, commit = os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]
    path = f"repos/{repository}/actions/workflows/ci.yml/runs"
    path += f"?branch=main&status=success&head_sha={commit}"
    runs = json.loads(subprocess.check_output(["gh", "api", path], text=True))
    found = tested(tool)
    if not runs["total_count"] or not found:
        sys.exit(f"::error::CI has not passed for {commit}, or its packages are gone")
    run = found[0]["workflow_run"]
    print(f"Tested in run {run['id']} as {run['head_sha']}")
    path = f"repos/{repository}/actions/artifacts/{found[0]['id']}/zip"
    archive = zipfile.ZipFile(io.BytesIO(subprocess.check_output(["gh", "api", path])))
    archive.extractall(folder)
    subprocess.check_call(["sha256sum", "-c", "SHA256SUMS"], cwd=folder)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write(f"tool={tool}\nversion={version}\n")


if __name__ == "__main__":
    main()
