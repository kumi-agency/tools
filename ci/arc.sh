
test_it() {
  step "arc: build ash" provide ash
  export ARC_TEST_ASH=$RUNNER_TEMP/provided/ash
  lint_and_test arc
}

build() {
  cargo build --release "${options[@]}" -p arc --bin arc
}

try_it() {
  needs_nothing "$1/arc"
  if [ "$system" = linux ]; then docker run --rm -v "$1/arc:/arc" alpine:3 /arc --version; fi
}
