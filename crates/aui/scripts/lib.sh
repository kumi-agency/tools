failed=()
out=
code=0

ok() { echo "ok     $1"; }
bad() {
  echo "FAILED $1"
  printf '%s\n' "${2:-}" | head -c 4000 | sed 's/^/       | /'
  failed+=("$1")
}
call() {
  code=0
  out=$("$aui" "$@" 2>&1) || code=$?
  echo "\$ aui $* (exit $code)"
  printf '%s\n' "$out" | head -n 40 | sed 's/^/       | /'
}
is() { if [ "$2" = "$code" ]; then ok "$1"; else bad "$1" "expected exit code $2, found $code: $out"; fi; }
has() { case $out in *"$2"*) ok "$1" ;; *) bad "$1" "no '$2' in: $out" ;; esac; }
number_of() { printf '%s\n' "$out" | grep -F "$1" | grep -o 'e[0-9]*' | head -n 1; }
person() {
  if [ "$(uname -s)" = Darwin ]; then
    script -q /dev/null "$aui" "$@"
  else
    script -qec "$(printf '%q ' "$aui" "$@")" /dev/null
  fi
}
finish() {
  if [ ${#failed[@]} -gt 0 ]; then
    printf 'failed: %s\n' "${failed[@]}"
    exit 1
  fi
  echo "all is well"
}
