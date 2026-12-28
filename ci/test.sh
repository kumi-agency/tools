#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tool=$1
: "${TARGET:?}" "${RUNNER_TEMP:?}"
source ci/lib.sh
version=$(version_of "$tool")
name=$tool-$version-$TARGET
source "ci/$tool.sh"

test_it
stop_if_failed
export ARC_RELEASE=1
build
step "$tool: pack" pack "$tool"
stop_if_failed
step "$tool: try the package" try_it "$here/try/$name"
stop_if_failed
echo "$name is fine"
