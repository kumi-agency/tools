#!/bin/sh
name=$(basename "$0")
here=$(dirname "$0")
command=
input=
for arg in "$@"; do
  case "$arg" in
    --stdin) input=yes ;;
    -*) ;;
    *) [ -n "$command" ] || command=$arg ;;
  esac
done
[ "$1" != --version ] || command=version
{
  printf '%s' "$name"
  printf ' %s' "$@"
  [ -z "$input" ] || printf ' < %s' "$(cat)"
  echo
} >> "$here/calls"
number=$(cat "$here/$name-$command.count" 2> /dev/null || echo 0)
number=$((number + 1))
echo "$number" > "$here/$name-$command.count"
while [ "$number" -gt 1 ] && [ ! -f "$here/$name-$command.$number" ]; do
  number=$((number - 1))
done
answer=$here/$name-$command.$number
if [ ! -f "$answer" ]; then
  echo "no answer for $name $command" >&2
  exit 64
fi
if grep -q '^sleep' "$answer"; then
  exec sleep 300
fi
cat "$answer"
! grep -q '"ok":false' "$answer"
