# ash

Runs commands in one or several directories with bounded output, for AI agents. Not the Almquist shell.

## Install

```sh
version=0.3.1
case "$(uname -sm)" in
  "Darwin arm64") target=aarch64-apple-darwin ;;
  "Linux x86_64") target=x86_64-unknown-linux-musl ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl ;;
esac
name=ash-$version-$target
url=https://github.com/kumi-agency/tools/releases/download/ash-v$version
curl -fsSL -O "$url/$name.tar.gz" -O "$url/SHA256SUMS" &&
  grep " $name.tar.gz" SHA256SUMS > SUM &&
  { sha256sum -c SUM || shasum -a 256 -c SUM; } &&
  tar -xzf "$name.tar.gz" &&
  mkdir -p ~/.local/bin ~/.claude/skills/agent-tools &&
  mv "$name/ash" ~/.local/bin/ &&
  ~/.local/bin/ash skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on Apple silicon, Linux on x86_64 and aarch64. Windows on x86_64: `ash-0.3.1-x86_64-pc-windows-msvc.zip`. Where the system has another `ash`, as Alpine does, put this one behind it on `PATH`.

## Use

`ash skills guide` is a short skill for all of these tools that are installed. More: `ash --help`, then `ash skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
