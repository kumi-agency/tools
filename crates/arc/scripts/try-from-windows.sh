#!/usr/bin/env bash
set -u
arc=$(realpath "$1")
windows=$2
linux=$3
runner=$(cygpath -w "$(realpath "$4")")
export ARC_SESSION=try-$$ MSYS2_ARG_CONV_EXCL='*'
here=$(mktemp -d)
cd "$here" || exit 1
failed=()

ok() { echo "ok     $1"; }
bad() {
  echo "FAILED $1"
  printf '%s\n' "${2:-}" | head -c 3000 | sed 's/^/       | /'
  failed+=("$1")
}
is() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1" "expected $2, found $3: $out"; fi; }
has() { case $3 in *"$2"*) ok "$1" ;; *) bad "$1" "no '$2' in: $3" ;; esac; }
call() { code=0; out=$(timeout -k 5 100 "$arc" "$@" 2>&1) || code=$?; }

call node add win "$windows"; is "node add of a Windows" 0 "$code"; echo "$out"
call node add unix "$linux" --runner-binary "$runner"; is "node add of a Linux" 0 "$code"; echo "$out"
[ ${#failed[@]} = 0 ] || exit 1
for node in win unix; do
  call node doctor $node; is "$node: doctor" 0 "$code"
  call run -n $node --shell 'echo hello'; is "$node: run" 0 "$code"; has "$node: its output" hello "$out"
  call run -n $node --shell 'exit 7'; is "$node: exit code" 7 "$code"
  call run -n $node --detach-after 0 -- ping -n 1 127.0.0.1; is "$node: in the background" 75 "$code"
  call stop $node --all
  mkdir -p p/src; echo one > p/src/a; printf '#!/bin/sh\necho ran\n' > p/run.sh
  call push p $node:from-windows/proj; is "$node: push" 0 "$code"; echo "$out"
  call push p $node:from-windows/proj; has "$node: nothing the second time" "sent 0 files" "$out"
  call pull $node:from-windows/proj/src/a back-$node; is "$node: pull" 0 "$code"
  is "$node: the same" one "$(cat back-$node)"
  head -c 30000000 /dev/urandom > big
  call push big $node:from-windows/big; is "$node: a large file" 0 "$code"; echo "$out"
  call pull $node:from-windows/big big-$node; cmp big big-$node && ok "$node: it comes back" || bad "$node: it comes back"
done
call run -n unix -C from-windows/proj -- ./run.sh; is "a script can be run there" 0 "$code"; has "its output" ran "$out"
call run -n unix --detach-after 0 --shell 'sleep 6; echo finished; exit 3'; is "a job goes on" 75 "$code"
number=$(echo "$out" | grep -o 'unix#[0-9]*' | head -1)
call wait "$number"; is "its exit code" 3 "$code"; has "its output" finished "$out"
call start unix:web --wait-port 8099 -- python3 -m http.server 8099 --bind 127.0.0.1; is "a service" 0 "$code"
call forward -n unix 0:8099; is "a forward" 0 "$code"; echo "$out"
port=$(echo "$out" | grep -o '127.0.0.1:[0-9]*' | head -1)
has "through the forward" "Directory listing" "$(curl -s --max-time 10 "http://$port/")"
call forward --list; has "it is listed" "$port" "$out"
call forward --stop --all; is "it is stopped" 0 "$code"
curl -s --max-time 5 "http://$port/" > /dev/null && bad "nothing is left of it" || ok "nothing is left of it"
call stop unix:web; is "the service is stopped" 0 "$code"
call run --all --shell 'echo hello'; is "both at once" 0 "$code"; has "how many" "2 nodes: 2 ok" "$out"
timeout 100 "$arc" run -n unix --shell 'sleep 8; echo survived' > out 2>&1 & pid=$!
sleep 4
taskkill //F //T //PID "$(cat /proc/$pid/winpid)" > /dev/null 2>&1
wait $pid
number=$("$arc" status unix | grep -o '#[0-9]*' | head -1)
call wait "unix$number"; is "a job outlives arc" 0 "$code"; has "its whole output" survived "$out"
for node in win unix; do call node rm $node; is "$node: node rm" 0 "$code"; done
if [ ${#failed[@]} -gt 0 ]; then
  printf 'FAILED: %s\n' "${failed[@]}"
  exit 1
fi
echo "all is well"
