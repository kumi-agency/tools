
test_it() {
  step "ard: install jj" install_jj
  export PATH="$RUNNER_TEMP/jj:$PATH" ARD_TEST_NEEDS_JJ=1
  local only=()
  if [ "$system" = windows ]; then
    for test in cli diff elsewhere formats habits history note places read search search_stdin shim skills sql table; do
      only+=(--test "$test")
    done
  fi
  lint_and_test ard ${only[@]+"${only[@]}"}
}

build() {
  cargo build --release "${options[@]}" -p ard
}

try_it() {
  local package=$1
  needs_nothing "$package/ard$exe"
  cd "$here/try"
  "$package/ard" shims shims
  "$package/ard" exec --shims shims -- "$BASH" -c "head -n 3 '$name/README.md'" | tee output
  grep -q 'README.md:1-3 of ' output
  if [ "$system" = linux ]; then
    docker run --rm -v "$package:/package:ro" alpine:3 \
      /package/ard search '^# ard$' /package/README.md | tee output
    grep -q '^1 match in 1 file' output
  fi
}
