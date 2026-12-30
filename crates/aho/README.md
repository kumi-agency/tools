# aho

Agent handover: shows where the work of a session stands, and keeps its decisions, next steps and notes about code, for AI agents.

## Install

```sh
version=0.1.0
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac
name=aho-$version-$target
url=https://github.com/kumi-agency/tools/releases/download/aho-v$version
curl -fsSL -O "$url/$name.tar.gz" -O "$url/SHA256SUMS" &&
  grep " $name.tar.gz" SHA256SUMS > SUM &&
  { sha256sum -c SUM || shasum -a 256 -c SUM; } &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin ~/.claude/skills/agent-tools &&
  mv "$name/aho" ~/.local/bin/ &&
  ~/.local/bin/aho skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on arm64. Linux on arm64 and x86_64. Windows on x86_64: `aho-0.1.0-x86_64-pc-windows-msvc.zip`.

## Use

`aho skills guide` is a short skill for all of these tools that are installed. More: `aho --help`, then `aho skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
