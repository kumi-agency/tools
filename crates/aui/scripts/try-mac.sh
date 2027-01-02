#!/usr/bin/env bash
set -u
aui=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
source "$(dirname "$0")/lib.sh"
state=$(mktemp -d)
export AUI_STATE_DIR=$state/aui ASH_SESSION=try
cd "$state" || exit 1
sw_vers
agent-desktop permissions

desktop() {
  echo 'one' > note.txt
  open -a TextEdit note.txt
  sleep 5
  call targets; is "targets" 0
  call use note.txt; is "use" 0
  call view; is "view" 0; has "the text" one
  if [ "$code" != 0 ]; then return; fi
  local field
  field=$(number_of '[textfield]')
  call type "$field" --clear 'aui 验收 日本語'; is "type" 0; has "the new text" '验收 日本語'
  call type "$field" '!'; is "type more" 0
  call screen shot.png; echo "a picture: exit code $code"
  call status; is "status" 0; has "it can be read" "reads: yes"
  call handoff '看看文字对不对'; is "handoff" 0; has "a dialog" "in the dialog"
  sleep 5
  screencapture -x screen.png
  call click e1; is "nobody operates it now" 75
  call targets
  ASH_SESSION=person
  local window
  window=$(printf '%s\n' "$out" | grep -i osascript | cut -d ' ' -f 1 | head -n 1)
  call use "$window"; is "the dialog is there" 0
  call view; has "its question" '看看文字对不对'
  local comment reject
  comment=$(number_of '[textfield]')
  reject=$(number_of '"Reject"')
  call type "$comment" --clear '少了句号'; is "a comment" 0
  call click "$reject"; echo "pressed: exit code $code"
  ASH_SESSION=try
  call wait --timeout 20s; is "rejected" 10; has "the comment" '少了句号'; has "in a dialog" "answered in a dialog"
}

simulator() {
  local device
  device=$(xcrun simctl list devices available | grep -E 'iPhone' | head -n 1 | grep -oE '[0-9A-F-]{36}')
  xcrun simctl boot "$device"
  xcrun simctl bootstatus "$device" -b | tail -n 2
  xcrun simctl launch "$device" com.apple.Preferences
  sleep 10
  sim-use --version
  call use "ios:$device"; is "use a simulator" 0
  for _ in 1 2 3 4 5 6; do
    call view
    [ "$code" != 0 ] || break
    sleep 10
  done
  is "view of a simulator" 0; has "Settings" General
  local general
  general=$(number_of '"General"')
  call click "$general"; is "tap" 0; has "the next page" About
  call view --find about
  call scroll down; is "scroll" 0
  call key home; is "home" 0
  xcrun simctl launch "$device" com.apple.Preferences
  sleep 3
  call view --find search
  call screen phone.png; is "a picture of a simulator" 0
  local search
  search=$(number_of Search)
  if [ -n "$search" ]; then
    call type "$search" 'wifi'; is "type on a simulator" 0
    call type "$search" --clear '通用'; echo "pasted: exit code $code"
  fi
  call handoff 'OK?' --no-dialog; is "handoff of a simulator" 0
  person pass 'fine' < /dev/null
  call wait; is "passed" 0; has "its comment" fine
}

for part in "${@:2}"; do
  echo "== $part"
  "$part"
done
finish
