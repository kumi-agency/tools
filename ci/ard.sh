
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

test_it() {
  step "ard: install jj" install_jj
  export PATH="$RUNNER_TEMP/jj:$PATH" ARD_TEST_NEEDS_JJ=1
  local only=()
  if [ "$system" = windows ]; then
    for test in cli diff elsewhere habits history note places read search search_stdin shim skills; do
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
