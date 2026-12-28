#!/bin/sh
set -eu
arc=$1
ARC_SESSION=try-$$
export ARC_SESSION
folder=$(mktemp -d)
said=$folder/said

fail() {
    echo "FAILED: $1"
    exit 1
}

ends_with() {
    expected=$1
    shift
    code=0
    "$@" > "$said" 2>&1 || code=$?
    cat "$said"
    [ "$code" = "$expected" ] || fail "the exit code is $code and not $expected"
}

says() {
    grep -qF -- "$1" "$said" || fail "it does not say: $1"
}

"$arc" node add mac "$2" --tag here
"$arc" node add linux "$4" --runner-binary "$5"

echo "=== one Linux, from a Mac"
"$(dirname "$0")/try-machine.sh" "$arc" "$4"

echo "=== both have succeeded, and nothing is mixed"
ends_with 0 "$arc" run --all --shell 'for i in 1 2 3 4; do echo "$(uname) $i"; sleep 0.5; done'
grep -E '^(Linux|Darwin) |^\[(linux|mac)\]' "$said" | cut -d ' ' -f 1,2 | sed 's/#.*//' > "$folder/groups"
printf '%s\n' '[linux] ' 'Linux 1' 'Linux 2' 'Linux 3' 'Linux 4' \
    '[mac] ' 'Darwin 1' 'Darwin 2' 'Darwin 3' 'Darwin 4' | diff - "$folder/groups" ||
    fail "the output is mixed"
says "[arc] 2 nodes: 2 ok"
ends_with 0 "$arc" run --tag macos -- uname
grep -q Linux "$said" && fail "the tag has chosen another node"

echo "=== one has failed"
ends_with 1 "$arc" run --all --shell 'test "$(uname)" = Darwin'
says "1 ok, 1 failed (linux)"
ends_with 3 "$arc" run --all --fail-fast --shell 'test "$(uname)" = Linux && sleep 60; sleep 2; exit 3'
says "1 failed (mac), 1 ended by --fail-fast (linux)"

echo "=== both go on"
ends_with 75 "$arc" run --all --detach-after 0 --shell 'sleep 3; uname'
wait=$(sed -n 's/^      Wait:  `arc \(.*\)`$/\1/p' "$said")
ends_with 0 "$arc" $wait
says Linux
says Darwin
says "2 jobs: 2 ok"

echo "=== one of three is gone"
"$arc" node add again "$3"
sh -c "$TURN_OFF"
ends_with 125 "$arc" run --all -- uname
says "[linux] unreachable: "
says "3 nodes: 2 ok, 1 unreachable (linux)"
says 'Retry: `arc run -n linux -- uname`'
ends_with 0 "$arc" run --all --skip-offline -- uname
says "3 nodes: 2 ok, 1 unreachable (linux)"
rm -r "$folder"
echo "all is well"
