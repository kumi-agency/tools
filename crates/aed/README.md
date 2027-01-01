# aed

Edits files by exact text, all or nothing, for AI agents.

## Install

```sh
version=0.5.0
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Darwin x86_64") target=x86_64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac
name=aed-$version-$target
url=https://github.com/kumi-agency/tools/releases/download/aed-v$version
curl -fsSL -O "$url/$name.tar.gz" -O "$url/SHA256SUMS" &&
  grep " $name.tar.gz" SHA256SUMS > SUM &&
  { sha256sum -c SUM || shasum -a 256 -c SUM; } &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin ~/.claude/skills/agent-tools &&
  mv "$name/aed" ~/.local/bin/ &&
  ~/.local/bin/aed skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS and Linux on arm64 and x86_64. Windows on x86_64: `aed-0.5.0-x86_64-pc-windows-msvc.zip`.

## Use

`aed skills guide` is a short skill for all of these tools that are installed. More: `aed --help`, then `aed skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
