#!/bin/sh
set -eu

main() {
  from=${TOOLS_FROM:-https://github.com/kumi-agency/tools/releases}
  case "$from" in /*) from=file://$from ;; esac
  case "$(uname -sm)" in
    "Darwin arm64") target=aarch64-apple-darwin ;;
    "Linux x86_64" | "Linux amd64") target=x86_64-unknown-linux-musl ;;
    "Linux aarch64" | "Linux arm64") target=aarch64-unknown-linux-musl ;;
    *) stop "there are no packages for $(uname -sm)" ;;
  esac
  for program in curl tar; do
    command -v "$program" > /dev/null || stop "$program is missing"
  done
  folder=$(mktemp -d)
  trap 'rm -rf "$folder"' EXIT
  get latest/download/packages packages
  version=$(sed -n "s/^arc \([^ ]*\) $target .*/\1/p" "$folder/packages")
  expected=$(sed -n "s/^arc [^ ]* $target //p" "$folder/packages")
  [ -n "$version" ] || stop "there is no package of arc for $target"
  name=arc-$version-$target
  get "download/arc-v$version/$name.tar.gz" arc.tar.gz
  [ "$(sum_of "$folder/arc.tar.gz")" = "$expected" ] ||
    stop "$name.tar.gz does not have the sum that the release names"
  tar -xzf "$folder/arc.tar.gz" -C "$folder"
  "$folder/$name/arc" upgrade ${TOOLS_FROM:+--from "$TOOLS_FROM"} < /dev/null
}

stop() {
  echo "nothing was installed: $1" >&2
  exit 1
}

get() {
  curl -fsSL --retry 2 --connect-timeout 10 -o "$folder/$2" "$from/$1" ||
    stop "cannot download $from/$1"
}

sum_of() {
  if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi |
    cut -d ' ' -f 1
}

main
