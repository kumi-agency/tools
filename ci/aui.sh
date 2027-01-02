
test_it() {
  lint_and_test aui
}

build() {
  cargo build --release "${options[@]}" -p aui
}

try_it() {
  local aui=$1/aui code=0
  needs_nothing "$aui"
  "$aui" skills | grep -qx '# aui'
  AUI_STATE_DIR=$(mktemp -d)/aui "$aui" view || code=$?
  test "$code" = 125
}
