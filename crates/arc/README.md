# arc

Runs commands and moves files on other machines through SSH, for AI agents.

## Install

```sh
version=0.2.0
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac
name=arc-$version-$target
url=https://github.com/kumi-agency/tools/releases/download/arc-v$version
curl -fsSL -O "$url/$name.tar.gz" -O "$url/SHA256SUMS" &&
  grep " $name.tar.gz" SHA256SUMS > SUM &&
  { sha256sum -c SUM || shasum -a 256 -c SUM; } &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin ~/.claude/skills/arc &&
  mv "$name/arc" ~/.local/bin/ &&
  ~/.local/bin/arc --help > ~/.claude/skills/arc/SKILL.md
```

macOS on Apple silicon, Linux on x86_64 and aarch64. Windows on x86_64: `arc-0.2.0-x86_64-pc-windows-msvc.zip`. The same holds for the other machines. `arc node add` installs `arc` there.

## Use

`arc --help`, then `arc skills COMMAND` for everything about one command.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
