
case "$(uname -s)" in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  *) system=windows ;;
esac
here=$PWD
options=(--locked --target "$TARGET")
failed=()

step() {
  local title=$1 code
  shift
  echo "::group::$title"
  set +e
  (set -e; "$@")
  code=$?
  set -e
  echo "::endgroup::"
  if [ "$code" != 0 ]; then
    echo "::error::$title failed with exit code $code"
    failed+=("$title")
  fi
}

stop_if_failed() {
  [ ${#failed[@]} = 0 ] || { printf 'failed: %s\n' "${failed[@]}"; exit 1; }
}

version_of() {
  cargo metadata --no-deps --locked --format-version 1 |
    jq -r --arg name "$1" '.packages[] | select(.name == $name) | .version' | tr -d '\r'
}

lint_and_test() {
  step "$1: clippy for $TARGET" cargo clippy -p "$1" "${options[@]}" --all-targets -- -D warnings
  step "$1: tests on $TARGET" cargo test -p "$1" "${options[@]}" --no-fail-fast
}

provide() {
  local folder=$RUNNER_TEMP/provided
  mkdir -p "$folder"
  for tool in "$@"; do
    cargo build "${options[@]}" -p "$tool" --bin "$tool"
    cp "target/$TARGET/debug/$tool" "$folder/"
    "$folder/$tool" --version
  done
}

pack() {
  local tool=$1 suffix=""
  [ "$system" != windows ] || suffix=.exe
  mkdir -p "dist/$name" try
  cp "crates/$tool/README.md" LICENSE "crates/$tool/THIRD-PARTY-LICENSES" \
    "target/$TARGET/release/$tool$suffix" "dist/$name/"
  if [ "$system" = windows ]; then
    (cd dist && 7z a -bso0 -tzip "$name.zip" "$name")
    (cd try && 7z x -y -bso0 "../dist/$name.zip")
  else
    (cd dist && COPYFILE_DISABLE=1 tar -czf "$name.tar.gz" "$name")
    tar -xzf "dist/$name.tar.gz" -C try
    test "$(tar -tzf "dist/$name.tar.gz" | LC_ALL=C sort | xargs)" = \
      "$name/ $name/LICENSE $name/README.md $name/THIRD-PARTY-LICENSES $name/$tool"
  fi
  rm -r "dist/$name"
  test "$("try/$name/$tool$suffix" --version | tr -d '\r')" = "$tool $version"
}

needs_nothing() {
  local program=$1
  case "$TARGET" in
    *-apple-darwin)
      case "$TARGET" in
        aarch64-*) test "$(lipo -archs "$program")" = arm64 ;;
        *) test "$(lipo -archs "$program")" = x86_64 ;;
      esac
      if otool -L "$program" | tail -n +2 | grep -vE '^\s+(/usr/lib/|/System/)'; then return 1; fi
      ;;
    *-musl)
      file "$program" | tee /dev/stderr | grep -qE 'static(ally|-pie) linked'
      ;;
  esac
}
