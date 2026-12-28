#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
phase=$1 tool=$2
: "${TARGET:?}" "${RUNNER_TEMP:?}"
source ci/lib.sh
version=$(version_of "$tool")
name=$tool-$version-$TARGET
source "ci/$tool.sh"
case "$TARGET" in *-apple-darwin) source ci/apple.sh ;; esac

if [ "$phase" = test ]; then
  test_it
  stop_if_failed
  exit
fi

export ARC_RELEASE=1
build
[ "$system" = macos ] || step "$tool: pack" pack "$tool"
stop_if_failed
runs || exit 0
step "$tool: unpack" unpack "$tool"
stop_if_failed
step "$tool: try the package" try_it "$here/try/$name"
stop_if_failed
echo "$name is fine"
