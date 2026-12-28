
made=$here/target/made/$TARGET/$tool

list_of() {
  echo "$made/$(printf '%s\n' "$@" | cksum | cut -d ' ' -f 1)"
}

if [ "$system" = macos ]; then
  cargo() {
    case "$1" in
      build | clippy) return 0 ;;
      test) ;;
      *) command cargo "$@"; return ;;
    esac
    local list code=0 program
    list=$(list_of "$@")
    test -s "$list"
    while [ $# -gt 0 ] && [ "$1" != -- ]; do shift; done
    [ $# = 0 ] || shift
    mkdir -p target/tmp
    for program in $(cat "$list"); do
      echo "Running $program"
      (set +u; cd "crates/$tool" && "$program" "$@") || code=1
    done
    return "$code"
  }
else
  case "$TARGET" in
    aarch64-*) export MACOSX_DEPLOYMENT_TARGET=11.0 ;;
    *) export MACOSX_DEPLOYMENT_TARGET=10.12 ;;
  esac
  mkdir -p "$made"

  make() {
    command cargo-zigbuild "$1" --message-format=json-render-diagnostics "${@:2}" |
      jq -c 'select(.executable) | [.executable, .profile.test]' > "$made/built"
    jq -r '.[0]' "$made/built" >> "$made/programs"
  }

  cargo() {
    case "$1" in
      build) make zigbuild "${@:2}" ;;
      clippy) command cargo-zigbuild "$@" ;;
      test)
        make test --no-run "${@:2}"
        jq -r 'select(.[1]) | .[0]' "$made/built" > "$(list_of "$@")"
        ;;
      *) command cargo "$@" ;;
    esac
  }
fi
