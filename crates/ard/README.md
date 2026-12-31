# ard

Reads and searches code, history, documents and logs within a character budget, for AI agents.

## Install

```sh
version=0.4.1
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac
name=ard-$version-$target
url=https://github.com/kumi-agency/tools/releases/download/ard-v$version
curl -fsSL -O "$url/$name.tar.gz" -O "$url/SHA256SUMS" &&
  grep " $name.tar.gz" SHA256SUMS > SUM &&
  { sha256sum -c SUM || shasum -a 256 -c SUM; } &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin ~/.claude/skills/agent-tools &&
  mv "$name/ard" ~/.local/bin/ &&
  ~/.local/bin/ard skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on Apple silicon, Linux on x86_64 and aarch64. Windows on x86_64: `ard-0.4.1-x86_64-pc-windows-msvc.zip`.

## Use

`ard skills guide` is a short skill for all of these tools that are installed. More: `ard --help`, then `ard skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
