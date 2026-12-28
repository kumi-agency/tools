
test_it() {
  [ "$system" != linux ] || export AED_TEST_NEEDS_ALL=1
  lint_and_test aed
}

build() {
  if [ "$TARGET" = aarch64-unknown-linux-gnu ]; then
    local lld
    lld=$(rustc --print sysroot)/lib/rustlib/$TARGET/bin/gcc-ld
    test -x "$lld/ld.lld"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-B$lld"
  fi
  cargo build --release "${options[@]}" -p aed
  if [ "$TARGET" = x86_64-unknown-linux-gnu ]; then
    step "aed: speed" cargo test -p aed --release "${options[@]}" --test performance -- \
      --ignored --nocapture --test-threads=1
  fi
}

try_in() {
  docker run --rm -v "$here/try/$name:/package:ro" -v "$here/crates/aed/scripts:/scripts:ro" \
    "$1" sh /scripts/try-package.sh /package "$version"
}

oldest_macos() {
  otool -l "$1" | awk '
    /LC_BUILD_VERSION|LC_VERSION_MIN_MACOSX/ { found = 1 }
    found && ($1 == "minos" || $1 == "version") { print $2; exit }'
}

try_it() {
  local package=$1 program=$1/aed glibc
  sh crates/aed/scripts/try-package.sh "$package" "$version"
  needs_nothing "$program"
  case "$TARGET" in
    *-linux-gnu)
      glibc=$(readelf -VW "$program" | sed -n 's/.*Name: \(GLIBC_[0-9.]*\) *Flags: none.*/\1/p' |
        sort -Vu | tail -n 1)
      echo "needs $glibc"
      test "$(printf '%s\n' "$glibc" GLIBC_2.34 | sort -V | tail -n 1)" = GLIBC_2.34
      try_in almalinux:9
      ;;
    *-linux-musl)
      readelf -d "$program" | tee dynamic
      if grep NEEDED dynamic; then return 1; fi
      try_in alpine:3
      try_in debian:11
      ;;
    aarch64-apple-darwin) test "$(oldest_macos "$program" | tee /dev/stderr)" = 11.0 ;;
    x86_64-apple-darwin) test "$(oldest_macos "$program" | tee /dev/stderr)" = 10.12 ;;
  esac
}
