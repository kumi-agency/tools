
test_library_alone() {
  local alone=(-p ash "${options[@]}" --no-default-features)
  if cargo tree "${alone[@]}" --edges normal | grep rquickjs; then return 1; fi
  cargo build "${alone[@]}" --example remote
  alone+=(--lib --test embed --test embed_threads --test format)
  cargo test --no-fail-fast "${alone[@]}"
  cargo clippy "${alone[@]}" --examples -- -D warnings
}

test_without_init() {
  local tests=(--test background --test embed --test embed_threads --test ending --test session)
  local list=$RUNNER_TEMP/executables executable
  cargo test -p ash "${options[@]}" "${tests[@]}" --no-run --message-format=json |
    jq -r 'select(.profile.test and .executable) | .executable' | tee "$list"
  test "$(wc -l < "$list")" = 5
  while read -r executable; do
    docker run --rm -v "$here:$here" -w "$here/crates/ash" alpine:3 "$executable" < /dev/null
  done < "$list"
}

test_gradle() {
  gradle --version
  timeout 600 cargo test -p ash --release "${options[@]}" --test gradle -- --ignored --nocapture --test-threads=1
}

test_maven() {
  mvn --version
  cargo test -p ash --release "${options[@]}" --test maven -- --ignored --nocapture
}

test_it() {
  step "ash: build ard and aed" provide ard aed
  export PATH="$RUNNER_TEMP/provided:$PATH"
  lint_and_test ash
  if [ "$system" = linux ] && runs; then
    step "ash: the library alone" test_library_alone
    step "ash: in a container without init" test_without_init
  fi
}

build() {
  cargo build --release "${options[@]}" -p ash --bin ash
  [ "$TARGET" != aarch64-unknown-linux-musl ] || return 0
  step "ash: speed" cargo test -p ash --release "${options[@]}" --test performance -- \
    --ignored --nocapture --test-threads=1
  case "$TARGET" in
    x86_64-unknown-linux-musl | x86_64-pc-windows-msvc)
      step "ash: Gradle" test_gradle
      step "ash: Maven" test_maven
      ;;
  esac
}

try_it() {
  local ash=$1/ash
  needs_nothing "$ash"
  if [ "$system" = linux ]; then
    test "$(docker run --rm -v "$ash:/ash" alpine:3 /ash run 'echo a | wc -l' | tail -n 1 | xargs)" = 1
  fi
  export ASH_SESSION=package
  "$ash" use "$1"
  "$ash" run 'head -n 1 README.md && ls | sort' | tee output
  grep -qx '# ash' output
  test "$("$ash" eval 'return (await ash.run("echo a")).stdout')" = '"a\n"'
  "$ash" run --detach-after 100ms -- sleep 1 || test $? = 75
  "$ash" wait 3
  "$ash" end
}
