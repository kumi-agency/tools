#!/usr/bin/env bash
set -u
aui=$(realpath "$1")
source "$(dirname "$0")/lib.sh"
state=$(mktemp -d)
export AUI_STATE_DIR=$state/aui ASH_SESSION=try LC_ALL=C.UTF-8
cd "$state" || exit 1
gsettings set org.gnome.desktop.interface toolkit-accessibility true
/usr/libexec/at-spi-bus-launcher --launch-immediately &
openbox > /dev/null 2>&1 &
sleep 1
gnome-calculator > /dev/null 2>&1 &
zenity --entry --title=Note --text=Name > /dev/null 2>&1 &
for _ in $(seq 20); do
  sleep 1
  [ "$("$aui" targets | grep -c '^desktop:')" -lt 2 ] || break
done

call targets; is "targets" 0; has "the calculator" gnome-calculator
call use gnome-calculator; is "use" 0
call view; is "view" 0; has "a button" '[button] "7"'
seven=$(number_of '"7"')
plus=$(number_of '"+"')
equals=$(number_of '"="')
call click "$seven"; is "click" 0; has "its effect" 'value="7"'
call click "$plus"; is "the next one" 0
call click "$seven"; is "the same one again" 0
call click "$equals"; is "the last one" 0; has "the sum" 14
call screen shot.png; is "a picture" 0
file shot.png | grep PNG || bad "it is a PNG"
call click e999; is "a number that was never there" 1
call handoff 'Is 14 right?' --no-dialog; is "handoff" 0
call click "$seven"; is "nobody operates it now" 75
call wait --timeout 1s; is "no answer yet" 75
call pass; is "the agent cannot answer" 125
person reject '应该是 15' < /dev/null
call wait; is "rejected" 10; has "the comment" '应该是 15'

call use Note; is "another window" 0
call view; is "its view" 0
field=$(number_of '[textfield]')
call type "$field" --clear 'aui 验收 日本語'; is "type" 0; has "the text" 'aui 验收 日本語'
call status; is "status" 0; has "it can be read" "reads: yes"
call key cmd+nothing; [ "$code" != 0 ] && ok "a wrong key" || bad "a wrong key" "$out"
finish
