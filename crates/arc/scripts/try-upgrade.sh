#!/usr/bin/env bash
set -euo pipefail
packages=$(cd "$1" && pwd) old=$2 node=${3:-}
root=$(mktemp -d /tmp/upgrade.XXXXXX)
export HOME=$root/home TMPDIR=$root/tmp TOOLS_FROM=$root/releases ASH_SESSION=upgrade
unset CLAUDE_CODE_SESSION_ID ARC_SESSION
mkdir -p "$HOME/.local/bin" "$TMPDIR" "$TOOLS_FROM/latest/download" "$root/work"
export PATH="$HOME/.local/bin:$PATH"
tools=(ard aed ash arc aho)
github=https://github.com/kumi-agency/tools/releases/download
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac

at() { echo; echo "== $1"; }
versions() { for tool in "${tools[@]}"; do "$tool" --version; done; }
are() { test "$(versions | cut -d ' ' -f 2 | sort -u)" = "$1"; }
fails() { if "$@" > "$root/said" 2>&1; then cat "$root/said"; return 1; fi; cat "$root/said"; }

finish() {
  local code=$?
  ash end > /dev/null 2>&1 || true
  [ -z "$node" ] || arc stop box --all > /dev/null 2>&1 || true
  [ "$code" = 0 ] || echo "failed with exit code $code; see $root"
}
trap finish EXIT

at "releases of this build"
cp "$packages"/set/* "$TOOLS_FROM/latest/download/"
new=$(sed -n 's/^tools //p' "$packages/set/packages")
for tool in "${tools[@]}"; do
  version=$(sed -n "s/^$tool \([^ ]*\) $target .*/\1/p" "$packages/set/packages")
  mkdir -p "$TOOLS_FROM/download/$tool-v$version"
  cp "$packages/$tool/$tool-$version-$target.tar.gz" "$TOOLS_FROM/download/$tool-v$version/"
done

at "$old as plain programs"
for tool in "${tools[@]}"; do
  name=$tool-$old-$target
  curl -fsSL --retry 3 "$github/$tool-v$old/$name.tar.gz" | tar -xz -C "$root"
  mv "$root/$name/$tool" "$HOME/.local/bin/"
done
are "$old"

at "work that is under way"
cd "$root/work"
printf 'def one():\n    return 1\n' > a.py
ash bind work "$root/work"
ash start srv -- sleep 600
ash run -- echo before
aed replace 'return 1' 'return 2' a.py | tee "$root/edit"
undo=$(sed -n 's/.*(undo: \([a-z0-9]*\)).*/\1/p' "$root/edit")
aho add note a.py one 'kept over the upgrade'
if [ -n "$node" ]; then
  arc node add box "$node"
  arc start box:far -- sleep 600
fi

still_there() {
  ash status srv | tee "$root/said"
  grep -q running "$root/said"
  ash log 2 | grep -qx before
  ash @work -- test -f a.py
  aho notes | tee "$root/said"
  grep -q 'kept over the upgrade' "$root/said"
  [ -z "$node" ] || arc status box:far | grep far
}

at "the first time, with the script"
sh "$TOOLS_FROM/latest/download/install.sh"
versions
test "$(arc --version)" = "$(sed -n "s/^arc \([^ ]*\) $target .*/arc \1/p" "$packages/set/packages")"
guide=$HOME/.claude/skills/agent-tools/SKILL.md
grep -q '^name: agent-tools' "$guide"
still_there
aed undo "$undo" a.py
grep -q 'return 1' a.py

at "again, when there is nothing new"
arc upgrade --from "$TOOLS_FROM"

at "without a network, and with a package that is damaged"
before=$(versions)
fails arc upgrade --from http://127.0.0.1:1
mkdir "$root/bad"
cp -R "$TOOLS_FROM/." "$root/bad/"
sed "s/^tools .*/tools 99.0.0/" "$packages/set/packages" > "$root/bad/latest/download/packages"
for archive in "$root"/bad/download/ash-v*/*.tar.gz; do echo x >> "$archive"; done
fails arc upgrade --from "$root/bad"
grep -q 'nothing was changed' "$root/said"
fails env TOOLS_FROM=http://127.0.0.1:1 sh "$packages/set/install.sh"
test "$(versions)" = "$before"

at "back, and forth again"
arc upgrade --back
are "$old"
still_there
sh "$TOOLS_FROM/latest/download/install.sh"
test "$(versions)" = "$before"
arc upgrade --back > /dev/null
sh "$TOOLS_FROM/latest/download/install.sh" > /dev/null
arc upgrade --back > /dev/null
are "$old"
sh "$TOOLS_FROM/latest/download/install.sh"
still_there
ls -l "$HOME/.local/bin" "$HOME/.local/share/agent-tools"

echo
echo "the upgrade from $old to $new and back is fine"
