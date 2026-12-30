
case "$(uname -s)" in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  *) system=windows ;;
esac
exe=""
if [ "$system" = windows ]; then
  exe=.exe
  RUNNER_TEMP=$(cygpath -u "$RUNNER_TEMP")
fi
here=$PWD
options=(--locked --target "$TARGET")
failed=()

runs() { [ "$system" = macos ] || [[ "$TARGET" != *-apple-darwin ]]; }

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
  local tool=$1
  shift
  step "$tool: clippy for $TARGET" cargo clippy -p "$tool" "${options[@]}" --all-targets -- -D warnings
  step "$tool: tests on $TARGET" cargo test -p "$tool" "${options[@]}" --no-fail-fast "$@"
}

provide() {
  local folder=$RUNNER_TEMP/provided
  mkdir -p "$folder"
  for tool in "$@"; do
    cargo build "${options[@]}" -p "$tool" --bin "$tool"
    cp "target/$TARGET/debug/$tool$exe" "$folder/"
    if runs; then "$folder/$tool" --version; fi
  done
}

install_jj() {
  local sum archive=jj-v0.45.1-$TARGET.tar.gz
  [ "$system" != windows ] || archive=jj-v0.45.1-$TARGET.zip
  case "$TARGET" in
    aarch64-apple-darwin) sum=51ba42e3d0682616f6eb015045bfe45289b396f03511f9897f645ce8e9272743 ;;
    x86_64-unknown-linux-musl) sum=f35438350b5d61963aac5dd74ede510b31d6b9690769d1a6268cf058cc825f72 ;;
    aarch64-unknown-linux-musl) sum=7349a43dd5a20dbc998b10114daa0ee63d2ab863fb822c7eb6b0ebca5903cc69 ;;
    x86_64-pc-windows-msvc) sum=5dbf2619272c897394d34190a94b21a6ab8d1e8e59fcf7dfc173d8fa8aa90bf0 ;;
  esac
  mkdir -p "$RUNNER_TEMP/jj"
  cd "$RUNNER_TEMP/jj"
  curl -fsSLO --retry 3 "https://github.com/jj-vcs/jj/releases/download/v0.45.1/$archive"
  case "$system" in
    macos) echo "$sum  $archive" | shasum -a 256 -c - ;;
    *) echo "$sum  $archive" | sha256sum -c - ;;
  esac
  case "$archive" in
    *.zip) 7z x -y -bso0 "$archive" jj.exe ;;
    *) tar -xzf "$archive" ./jj ;;
  esac
}

pack() {
  local tool=$1
  mkdir -p "dist/$name"
  cp "crates/$tool/README.md" LICENSE "crates/$tool/THIRD-PARTY-LICENSES" \
    "target/$TARGET/release/$tool$exe" "dist/$name/"
  if [ "$system" = windows ]; then
    (cd dist && 7z a -bso0 -tzip "$name.zip" "$name")
    if [ "$tool" = arc ]; then
      (cd dist && tar -czf "$name.tar.gz" "$name" && tar -tzf "$name.tar.gz" "$name/arc.exe")
    fi
  else
    (cd dist && COPYFILE_DISABLE=1 tar -czf "$name.tar.gz" "$name")
    test "$(tar -tzf "dist/$name.tar.gz" | LC_ALL=C sort | xargs)" = \
      "$name/ $name/LICENSE $name/README.md $name/THIRD-PARTY-LICENSES $name/$tool"
  fi
  rm -r "dist/$name"
}

unpack() {
  local tool=$1
  mkdir -p try
  if [ "$system" = windows ]; then
    (cd try && 7z x -y -bso0 "../dist/$name.zip")
  else
    tar -xzf "dist/$name.tar.gz" -C try
  fi
  test "$("try/$name/$tool$exe" --version | tr -d '\r')" = "$tool $version"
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
