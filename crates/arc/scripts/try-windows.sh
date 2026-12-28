#!/bin/bash
set -u
arc=$1
runner=$2
admin=$3
user=${4:-}
linux=${5:-}
export ARC_SESSION=try-$$
tools=$(cd "$(dirname "$0")" && pwd)
here=$(mktemp -d)
cd "$here" || exit 1
failed=()

title() { echo; echo "=== $1"; }
ok() { echo "ok     $1"; }
bad() {
    echo "FAILED $1"
    printf '%s\n' "${2:-}" | head -c 3000 | sed 's/^/       | /'
    failed+=("$1")
}
is() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1" "expected: $2
found:    $3"; fi; }
has() { case $3 in *"$2"*) ok "$1" ;; *) bad "$1" "no '$2' in: $3" ;; esac; }
hasnt() { case $3 in *"$2"*) bad "$1" "'$2' in: $3" ;; *) ok "$1" ;; esac; }
call() { code=0; out=$(limited "$@" 2>&1) || code=$?; }
limited() { timeout -k 5 100 "$arc" "$@"; }
there() {
    timeout -k 5 60 ssh -n -o BatchMode=yes "$admin" powershell -NoProfile -NonInteractive -OutputFormat Text \
        -EncodedCommand "$(printf '$ProgressPreference="SilentlyContinue"\n%s' "$1" | iconv -t UTF-16LE | base64 -w0)" | tr -d '\r'
}
newest() { grep -o '"run":[0-9]*' | cut -d: -f2 | sort -n | tail -1; }
log_out() {
    for socket in /tmp/arc-"$(id -u)"/*; do
        [ -S "$socket" ] && ssh -o ControlPath="$socket" -O exit x 2>/dev/null
    done
    sleep 1
}
ARGS='import sys,json;print(json.dumps(sys.argv[1:]))'

title "every shell of a login"
key='HKLM:\SOFTWARE\OpenSSH'
for shell in cmd powershell pwsh bash; do
    case $shell in
        cmd) path= ;;
        powershell) path='C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' ;;
        pwsh) path='C:\Program Files\PowerShell\7\pwsh.exe' ;;
        bash) path='C:\Program Files\Git\bin\bash.exe' ;;
    esac
    if [ -n "$path" ]; then
        there "New-ItemProperty '$key' -Name DefaultShell -Value '$path' -Force" >/dev/null
    else
        there "Remove-ItemProperty '$key' -Name DefaultShell -ErrorAction SilentlyContinue" >/dev/null
    fi
    log_out
    call node add win "$admin" --force --runner-binary "$runner"
    is "node add with $shell" 0 "$code"
    echo "$out"
    call run -n win -- python -c "$ARGS" 'a  b' "it's" '"q"' '$HOME' '%PATH%' '^&|<>' 'end\' 'a\"b' '漢字 é' '' '*'
    has "arguments with $shell" '["a  b", "it'"'"'s", "\"q\"", "$HOME", "%PATH%", "^&|<>", "end\\", "a\\\"b", "\u6f22\u5b57 \u00e9", "", "*"]' "$out"
done
there "Remove-ItemProperty '$key' -Name DefaultShell -ErrorAction SilentlyContinue" >/dev/null
log_out

[ $code = 0 ] || { echo "nothing else can work"; exit 1; }

title "the node"
call node doctor win; is "doctor" 0 "$code"; echo "$out"
call status win; is "status" 0 "$code"; has "its tags" "windows,x86_64" "$out"
call node ls; echo "$out"

title "commands"
call run -n win --shell 'echo %USERNAME%&exit /b 3'; is "exit code" 3 "$code"; echo "$out"
call run -n win 'python -c "print(1)" && python -c "import sys; sys.exit(4)"'; is "a command line" 4 "$code"
call run -n win -- no-such-program; is "a missing program" 127 "$code"
for exit in 256 -1 3221225477 75 125; do
    call run -n win --json -- python -c "import os; os._exit($exit if $exit < 2**31 else $exit - 2**32)"
    case $exit in 75 | 125) is "exit code $exit" "$exit" "$code" ;; *) is "exit code $exit" 1 "$code" ;; esac
    echo "$out" | grep -o '"exit_code":[-0-9]*'
done
call run -n win --shell 'echo 中文 日本語 é'; has "letters of cmd" "中文 日本語 é" "$out"
call run -n win -- powershell -NoProfile -Command "'中文 日本語 é'"; has "letters of PowerShell" "中文 日本語 é" "$out"
call run -n win -C no-such-folder -- whoami; is "a missing directory" 125 "$code"; echo "$out"
limited run -n win --shell 'mkdir "d r\漢"' >/dev/null
for dir in 'd r/漢' 'd r\漢' '~/d r/漢'; do
    call run -n win -C "$dir" --shell cd; has "the directory $dir" 'd r\漢' "$out"
done

title "scripts"
printf 'param($a)\nWrite-Output "漢字 $a"\nexit 5\n' > s.ps1
call run -n win --script s.ps1 -- 'x y'; is "a script of PowerShell" 5 "$code"; has "its letters" "漢字 x y" "$out"
printf '@echo off\ngoto end\n:no\necho no\n:end\necho bat %%~1\nexit /b 6\n' > s.bat
call run -n win --script s.bat -- 'x y'; is "a script of cmd" 6 "$code"; has "its argument" "bat x y" "$out"; hasnt "its labels" "no" "$out"
printf '@echo "%%~1" "%%~2"\n' > quoted.bat
call run -n win --script quoted.bat -- 'a&whoami' '%OS%'; has "nothing of an argument runs" '"a&whoami" "%OS%"' "$out"
printf '#!/usr/bin/env python3\nimport sys, json; print(json.dumps(sys.argv[1:])); sys.exit(7)\n' > s
call run -n win --script s -- 'x y'; is "a script of Python" 7 "$code"; has "its arguments" '["x y"]' "$out"
printf 'echo "sh $1"; exit 8\n' > s.sh
call run -n win --script s.sh -- 'x y'; is "a script of sh" 8 "$code"; has "its argument" "sh x y" "$out"
printf '#!/usr/bin/env python3\nprint("python")\n' > first.ps1
call run -n win --script first.ps1; has "the first line counts first" python "$out"
call run -n win --script - < s.sh; is "a script from the input" 8 "$code"

title "jobs that outlive the connection"
JOB='import time
for n in range(8): print("line", n, flush=True); time.sleep(1)
raise SystemExit(9)'
for way in KILL TERM; do
    limited run -n win --json -- python -c "$JOB" > "out-$way" 2>&1 &
    pid=$!
    sleep 3
    kill -$way $pid; wait $pid 2>/dev/null
    log_out
    run=$(limited status win --json | newest)
    call wait "win#$run"; is "after SIG$way: exit code" 9 "$code"
    call log "win#$run"; has "after SIG$way: the whole log" "line 7" "$out"
done
call run -n win --detach-after 0 -- python -c "$JOB"; is "at once in the background" 75 "$code"
call start win:web --wait-port 8099 --wait-timeout 30s -- python -m http.server 8099 --bind 127.0.0.1
is "a service" 0 "$code"; echo "$out"
log_out
sleep 2
call status win; has "the service goes on" "web #" "$out"
call forward -n win 0:8099; is "a forward" 0 "$code"; echo "$out"
port=$(echo "$out" | grep -o '127.0.0.1:[0-9]*' | head -1)
has "through the forward" "Directory listing" "$(curl -s --max-time 10 "http://$port/")"
call stop win:web >/dev/null
curl -s --max-time 10 "http://$port/" >/dev/null
for _ in {1..20}; do sleep 0.5; call forward --list; [[ $out == *refused* ]] && break; done
has "a service that is gone" "refused" "$out"; echo "$out"
limited forward --stop --all >/dev/null
call forward -n win 0:9; has "a port without a service" "cannot connect" "$out"; echo "$out"; limited forward --stop --all >/dev/null

title "a network that breaks"
mkdir gate
python3 "$tools/gate.py" 2299 22 gate & gate=$!
trap 'kill $gate' EXIT
gate() { rm -f gate/done; echo "$1" > gate/next; mv gate/next gate/do; until [ -e gate/done ]; do sleep 0.01; done; }
sleep 1
ssh-keyscan -p 2299 localhost >> ~/.ssh/known_hosts 2>/dev/null
call node add net "ssh://$admin:2299" --runner-binary "$runner"; is "node add" 0 "$code"; echo "$out"
begun() { there "Get-Content ~/$1 -ErrorAction SilentlyContinue | Measure-Object -Line | % Lines"; }
LONG='import sys,time
open("begun","a").write("x\n")
for n in range(6): time.sleep(1); print("step", n, flush=True)
sys.exit(3)'
for way in cut close freeze; do
    there 'Remove-Item ~/begun -ErrorAction SilentlyContinue'
    limited run -n net -- python -c "$LONG" > out 2>&1 &
    pid=$!
    sleep 4
    gate $way
    code=0; wait $pid || code=$?; out=$(cat out)
    if [ $way = cut ]; then is "$way: connects anew" 3 "$code"; has "$way: all of the output" "step 5" "$out"
    else is "$way: tells that the job goes on" 75 "$code"; has "$way: says so" "connection lost" "$out"; fi
    gate open
    run=$(limited status net --json | newest)
    call wait "net#$run"; is "$way: the exit code" 3 "$code"; has "$way: the whole log" "step 5" "$out"
    is "$way: it has run once" 1 "$(begun begun)"
done
gate cut
s=$(date +%s%N); limited run -n net -- cmd /c exit 0 >/dev/null; whole=$((($(date +%s%N) - s) / 1000000))
count=20; lost=0
for ((n = 0; n < count; n++)); do
    limited run -n net --shell "echo x>> once-$n" > out 2>&1 & pid=$!
    sleep "$(awk "BEGIN { print $whole * (0.4 + 0.7 * $n / $count) / 1000 }")"
    gate cut
    code=0; wait $pid || code=$?
    echo "$n $code" >> codes
    [ $code = 125 ] && lost=$((lost + 1))
done
ran=$(there "0..$((count - 1)) | % { \"\$_ \" + @(Get-Content ~/once-\$_ -ErrorAction SilentlyContinue).Count }")
is "at most once, at $count moments" "$(sed 's/ 0$/ 1/; s/ 125$/ 0/' codes)" "$ran"
echo "$lost of $count never began"
for point in before registered started noted told; do
    there "Set-Content ~/.local/state/arc/kill-at $point -NoNewline -Encoding ascii"
    call run -n win --shell "echo x>> at-$point& echo done"
    if [ "$(there 'Test-Path ~/.local/state/arc/kill-at')" = True ]; then
        echo "this build does not end itself, so this is not tried"
        there 'Remove-Item ~/.local/state/arc/kill-at'
        break
    fi
    case $point in registered) want='125 0' ;; *) want='0 1' ;; esac
    is "a runner that is killed at '$point'" "$want" "$code $(there "@(Get-Content ~/at-$point -ErrorAction SilentlyContinue).Count")"
done
gate cut; before=$(cat gate/received)
call run -n net -- python -c 'import sys
for n in range(1000): print("%049d" % n)
print("error: broken"); sys.exit(2)'
gate cut; after=$(cat gate/received)
is "a long output" 2 "$code"; has "its error" "error: broken" "$out"
[ $((after - before)) -lt 20000 ] && ok "is shortened there ($((after - before)) bytes)" || bad "is shortened there" "$((after - before)) bytes"
run=$(limited status net --json | newest)
call log "net#$run:1-50"; has "any line of it" "$(printf '%049d' 49)" "$out"

title "two sessions"
call start win:mine -- python -c 'import time; time.sleep(600)'
ARC_SESSION=other-$$ limited start win:other -- python -c 'import time; time.sleep(600)' >/dev/null
call stop win --all; is "stop --all" 0 "$code"
out=$(ARC_SESSION=other-$$ limited status win 2>&1); has "leaves the others alone" "other #" "$out"
ARC_SESSION=other-$$ limited stop win --all >/dev/null

title "stop"
TREE='import subprocess, sys, time
subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)  # grandchild"])
print("ready", flush=True); time.sleep(600)'
call start win:tree --wait-pattern ready -- python -c "$TREE"; is "a tree of processes" 0 "$code"
call stop win:tree; is "stop" 0 "$code"; echo "$out"
is "nothing of it is left" 0 "$(there "@(Get-CimInstance Win32_Process | ? CommandLine -like '*# grandchild*' | ? Name -like 'python*').Count")"
POLITE='import signal, sys, time
def bye(*_): print("bye", flush=True); sys.exit(0)
signal.signal(signal.SIGBREAK, bye); print("ready", flush=True)
while True: time.sleep(0.1)'
call start win:polite --wait-pattern ready -- python -c "$POLITE"
call stop win:polite; call log win:polite; has "it may clean up" "bye" "$out"
call stop win --all; is "stop --all" 0 "$code"; echo "$out"
call run -n win --timeout 2s -- python -c "import time; time.sleep(60)"; is "the hard limit" 124 "$code"

title "push and pull"
mkdir -p p/src p/漢 && cd p || exit 1
git init -q . && git config core.precomposeunicode false
echo one > src/a; echo two > "漢/é f"; printf '#!/bin/sh\n' > run.sh; chmod +x run.sh; printf 'x\ny\n' > lf
mkdir target; echo built > target/x; echo target > .gitignore
long=$(printf 'abcdefghij%.0s' {1..12}); mkdir -p "$long/$long"; echo deep > "$long/$long/file"
call push . win:proj; is "push" 0 "$code"; echo "$out"
call push . win:proj; has "nothing the second time" "sent 0 files" "$out"
call run -n win -C proj --shell 'type src\a & type "漢\é f"'; has "it is there" "two" "$out"
call run -n win -C proj -- python -c "print(open('lf','rb').read())"; has "byte for byte" 'x\ny\n' "$out"
is "a long path" deep "$(limited pull "win:proj/$long/$long/file" ../long >/dev/null 2>&1; cat ../long)"
limited run -n win -C proj --shell 'mkdir target & echo own> target\own & echo mine> mine' >/dev/null
rm src/a; echo three > src/b
call push . win:proj; has "what is gone here goes there" "deleted 1" "$out"
call run -n win -C proj --shell 'dir /b /s /a-d'; hasnt "the deleted file" 'src\a' "$out"; has "the others stay" 'target\own' "$out"
limited run -n win -C proj --shell 'echo changed> src\b' >/dev/null
echo four > src/b; echo five > src/c
call push . win:proj; is "a conflict" 125 "$code"; has "its file" "src/b" "$out"
call run -n win -C proj --shell 'dir /b src'; hasnt "nothing was written" "c" "$(echo "$out" | tail -n +2)"
call push . win:proj --force; is "with --force" 0 "$code"
for name in aux.c 'a:b' 'C:c' 'a\b' '..\..\out' 'dot.' 'q?' 'NUL'; do
    echo x > "$name"
    call push . win:proj; is "the name $name" 125 "$code"; has "says so" "Windows" "$out"
    call push "./$name" 'win:proj\'; is "alone too" 125 "$code"; has "says so" "Windows" "$out"
    rm "$name"
done
echo "$out"
echo A > Case; echo a > case
call push . win:proj; is "two names that are one there" 125 "$code"; echo "$out"
rm Case case
echo A > BUILD; mkdir build; echo b > build/b
call push . win:proj; is "a file and a folder that are one there" 125 "$code"; echo "$out"
call push . win:proj --force; is "also with --force" 125 "$code"
rm -r BUILD build
ln -s src link; ln -s lf file-link
call push . win:proj; is "links" 0 "$code"; echo "$out"
call run -n win -C proj --shell 'type link\b & type file-link'; has "a link to a directory" four "$out"
rm link file-link
mkdir -p Kit/Versions/A/Headers; echo h > Kit/Versions/A/Headers/h
ln -s A Kit/Versions/Current; ln -s Versions/Current/Headers Kit/Headers
call push . win:proj; is "a link through a link" 0 "$code"
call run -n win -C proj --shell 'type Kit\Headers\h'; has "leads to a directory" h "$out"
call push . win:proj; has "and stays" "sent 0 files" "$out"
rm -r Kit
there 'New-Item -ItemType Directory ~/away, ~/linked -Force | Out-Null; New-Item -ItemType Junction ~/linked/j -Target ~/away -Force | Out-Null'
call pull win:linked ../linked; is "a link that leads out is not pulled" 125 "$code"; echo "$out"
limited push . win:proj >/dev/null 2>&1
limited run -n win -C proj --shell 'copy %SystemRoot%\System32\ping.exe tool.exe' >/dev/null
limited pull win:proj/tool.exe ../tool.exe >/dev/null; is "a program arrives whole" MZ "$(head -c 2 ../tool.exe)"
cp ../tool.exe tool.exe; call push . win:proj; is "taken over" 0 "$code"
limited start win:ping -C proj -- .\\tool.exe -n 600 127.0.0.1 >/dev/null
echo other >> tool.exe; echo six > src/d
call push . win:proj; is "a program that runs" 125 "$code"; has "is in use" "in use" "$out"; echo "$out"
call run -n win -C proj --shell 'dir /b src'; hasnt "nothing was written then" "d" "$(echo "$out" | tail -n +2)"
limited stop win:ping >/dev/null
call push . win:proj; is "once it has ended" 0 "$code"
there '1..40 | % { Set-Content ~/proj/read-$_ x; (Get-Item ~/proj/read-$_).IsReadOnly = $true }'
for ((n = 1; n <= 40; n++)); do echo y > read-$n; done
s=$(date +%s); call push . win:proj --force; is "files that cannot be changed" 125 "$code"
[ $(($(date +%s) - s)) -lt 5 ] && ok "says so at once" || bad "says so at once" "$(($(date +%s) - s))s"
there 'Remove-Item ~/proj/read-* -Force'; rm read-*
mkdir ../back; chmod +x run.sh; cp -p run.sh ../back/
call pull win:proj ../back; is "pull" 0 "$code"; echo "$out"
is "the same content" "" "$(diff -r -x .git -x target -x mine . ../back)"
[ -x ../back/run.sh ] && ok "still executable here" || bad "still executable here"
call push run.sh 'win:C:\one\two\'; is "a single file" 0 "$code"; echo "$out"
call push src/b win:~/x/y.txt; is "a single file with a name" 0 "$code"; echo "$out"
mkdir -p rs/src; printf '[package]\nname="t"\nversion="0.1.0"\nedition="2021"\n' > rs/Cargo.toml
echo 'fn main(){println!("first")}' > rs/src/main.rs
limited push rs win:rs >/dev/null
call run -n win -C rs --detach-after 100s -- cargo run -q; has "a build" first "$out"
echo 'fn main(){println!("second")}' > rs/src/main.rs; touch -d '2001-01-01' rs/src/main.rs
limited push rs win:rs >/dev/null
call run -n win -C rs --detach-after 100s -- cargo run -q; has "an older file is built again" second "$out"
cd ..

title "variables"
there '[Environment]::SetEnvironmentVariable("ARC_TRY", "new", "User")' >/dev/null
call run -n win --shell 'echo [%ARC_TRY%]'; has "a new one without a restart of the server" "[new]" "$out"
there '[Environment]::SetEnvironmentVariable("ARC_TRY", $null, "User")' >/dev/null
limited run -n win -- python -c "open('e.env','w').write('SECRET=abcdef123456\n')" >/dev/null
call run -n win --env-file e.env --shell 'echo %SECRET%'; has "a secret is hidden" "***" "$out"

title "another build while a job runs"
limited start win:old -- python -c "import time; time.sleep(600)" >/dev/null
call node refresh win --runner-binary "$runner"; is "the same program again" 0 "$code"; echo "$out"
call stop win:old; is "the old job can be stopped" 0 "$code"

if [ -n "$user" ]; then
    title "a user who is no administrator"
    call node add box "$user" --runner-binary "$runner"; is "node add" 0 "$code"; echo "$out"
    call run -n box --detach-after 0 --shell 'ping -n 5 127.0.0.1 >nul & echo done & exit /b 4'
    log_out
    call wait "box#$(limited status box --json | newest)"
    is "a job outlives the connection" 4 "$code"; has "its output" "done" "$out"
    call push p/src box:src; is "push" 0 "$code"
    ln -s b p/src/l; call push p/src box:src; echo "a link: $code $out"; rm p/src/l
    call run --all --shell 'whoami'; is "both at once" 0 "$code"; echo "$out"
    call stop box --all; call node rm box; is "node rm" 0 "$code"
fi

if [ -n "$linux" ]; then
    title "a Linux beside it"
    ssh-keyscan -p "$(echo "$linux" | grep -o '[0-9]*$')" localhost >> ~/.ssh/known_hosts 2>/dev/null
    call node rm net --force; call node rm box --force
    call node add linux "$linux"; is "node add" 0 "$code"; echo "$out"
    call run --all --shell 'echo hello'; is "both of them" 0 "$code"; echo "$out"
    has "each has its part" "[linux]" "$out"; has "the other one too" "[win]" "$out"; has "how many" "2 nodes: 2 ok" "$out"
    call run --all --shell 'exit 3'; is "a failure on both" 3 "$code"
    call run --tag windows --shell 'ver'; is "only that system" 0 "$code"; has "which one" "Windows" "$out"
    call run --all --shell 'command -v sh'; is "a failure on one" 1 "$code"; echo "$out"
    call node rm linux --force
fi

title "times"
for _ in 1 2 3; do
    log_out; s=$(date +%s%N); limited run -n win --shell 'exit 0' >/dev/null; e=$(date +%s%N); echo "first call $(((e - s) / 1000000))ms"
    s=$(date +%s%N); limited run -n win --shell 'exit 0' >/dev/null; e=$(date +%s%N); echo "next call $(((e - s) / 1000000))ms"
done
head -c 60000000 /dev/urandom > big
s=$(date +%s%N); limited push big win:big; e=$(date +%s%N); echo "60 MB there $(((e - s) / 1000000))ms"
s=$(date +%s%N); limited pull win:big back.big; e=$(date +%s%N); echo "60 MB back $(((e - s) / 1000000))ms"
cmp big back.big && ok "a large file" || bad "a large file"

echo
if [ ${#failed[@]} -gt 0 ]; then
    printf 'FAILED: %s\n' "${failed[@]}"
    exit 1
fi
echo "all is well"
