
test_it() {
  step "aho: build ard, aed and ash" provide ard aed ash
  step "aho: build aid" provide_aid
  step "aho: install jj" install_jj
  export PATH="$RUNNER_TEMP/provided:$RUNNER_TEMP/jj:$PATH" ARD_TEST_NEEDS_JJ=1
  lint_and_test aho
}

provide_aid() {
  cargo build "${options[@]}" -p ash --bin aid
  cp "target/$TARGET/debug/aid$exe" "$RUNNER_TEMP/provided/"
}

build() {
  cargo build --release "${options[@]}" -p aho
}

try_it() {
  local aho=$1/aho$exe
  needs_nothing "$aho"
  export ASH_SESSION=package AHO_STATE_DIR ARD_STATE_DIR
  AHO_STATE_DIR=$(mktemp -d)/aho ARD_STATE_DIR=$(mktemp -d)/ard
  if [ "$system" = windows ]; then
    AHO_STATE_DIR=$(cygpath -w "$AHO_STATE_DIR") ARD_STATE_DIR=$(cygpath -w "$ARD_STATE_DIR")
  fi
  "$aho" add next 'try it'
  "$aho" add note "$1/README.md" aho 'its name'
  "$aho" | tee output
  grep -qx '  1 try it' output
  grep -q 'aho: its name' output
  if [ "$system" = linux ]; then
    docker run --rm -v "$aho:/aho" alpine:3 sh -c '/aho add next x && /aho' | tail -n 1 | grep -qx '  1 x'
  fi
}
