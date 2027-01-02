# aui

Looks at and operates apps on the desktop, in iOS simulators and on Android, and lets a person accept or reject the result, for AI agents.

## Install

There is no release yet. From source, with Rust:

```sh
cargo install --locked --git https://github.com/kumi-agency/tools aui
mkdir -p ~/.claude/skills/aui && aui skills > ~/.claude/skills/aui/SKILL.md
```

macOS and Linux. [agent-desktop](https://github.com/vercel-labs/agent-desktop) operates the desktop, [sim-use](https://github.com/lycorp-jp/sim-use) simulators and Android:

```sh
npm install -g agent-desktop
brew install lycorp-jp/tap/sim-use
```

## Use

`aui --help`, then `aui skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
