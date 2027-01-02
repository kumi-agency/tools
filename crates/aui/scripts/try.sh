#!/usr/bin/env bash
set -u
aui=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
source "$(dirname "$0")/lib.sh"
state=$(mktemp -d)
export AUI_STATE_DIR=$state/aui ASH_SESSION=try
cd "$state" || exit 1
! command -v sw_vers > /dev/null || sw_vers
! command -v agent-desktop > /dev/null || agent-desktop permissions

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
  local window tree comment reject
  window=$(agent-desktop list-windows | jq -r '.data[] | select(.app_name == "osascript") | .id')
  call use "$window"; is "an agent cannot choose the dialog" 125
  tree=$(agent-desktop snapshot --window-id "$window")
  out=$tree; has "the dialog has the question" '看看文字对不对'
  comment=$(jq -r '[.. | objects | select(.role? == "textfield")][0].ref_id' <<< "$tree")
  reject=$(jq -r '[.. | objects | select(.role? == "button" and .name? == "Reject")][0].ref_id' <<< "$tree")
  agent-desktop set-value "$comment" '少了句号' > /dev/null
  agent-desktop click "$reject" > /dev/null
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
  xcrun simctl terminate "$device" com.apple.Preferences
  xcrun simctl launch "$device" com.apple.Preferences
  sleep 5
  call screen phone.png; is "a picture of a simulator" 0
  call view --find search
  local search
  search=$(number_of '[TextField]')
  call type "$search" wifi; is "type on a simulator" 0
  call view --find wifi; has "the text" Wifi
  search=$(number_of '[TextField]')
  [ -n "$search" ] || { call view; search=$(number_of Field\]); }
  call type "$search" --clear '通用 日本語'; is "replace it by Chinese" 0
  call view --find '通用'; has "the Chinese text" '通用 日本語'
  xcrun simctl terminate "$device" com.apple.Preferences
  xcrun simctl launch "$device" com.apple.Preferences
  sleep 5
  call view --find search
  search=$(number_of '[TextField]')
  call type "$search" '通用'; is "Chinese in an empty field" 0
  call view --find '通用'; has "that text" '通用'
  call handoff 'OK?' --no-dialog; is "handoff of a simulator" 0
  person pass 'fine' < /dev/null
  call wait; is "passed" 0; has "its comment" fine
}

android() {
  local device=emulator-5554
  sim-use android init --device "$device"
  sim-use devices
  adb -s "$device" shell am start -a android.settings.SETTINGS
  sleep 10
  call use "android:$device"; is "use an emulator" 0
  call view; is "view of an emulator" 0; has "Settings" ettings
  call view --find search
  local search
  search=$(number_of earch)
  call click "$search"; is "tap" 0
  sleep 3
  call view; is "the page for searching" 0
  search=$(number_of EditText)
  [ -n "$search" ] || search=$(number_of Field\])
  call type "$search" '显示 日本語'; is "type on an emulator" 0; has "the text" '显示 日本語'
  call type "$search" --clear wifi; is "replace it" 0; has "the new text" wifi
  call key back; is "back" 0
  call key home; is "home" 0
  call scroll down; is "scroll" 0
  call screen android.png; is "a picture of an emulator" 0
  call handoff 'OK?' --no-dialog; is "handoff of an emulator" 0
  person reject 'no' < /dev/null
  call wait; is "rejected" 10
}

for part in "${@:2}"; do
  echo "== $part"
  "$part"
done
finish
