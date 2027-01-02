# aed

Edits files by exact text, all or nothing, for AI agents.

## Install

[With the other tools](../../README.md#install), in one step. Alone: a package of `aed` from the [releases](https://github.com/kumi-agency/tools/releases), with its program in your `PATH`, and then

```sh
mkdir -p ~/.claude/skills/agent-tools && aed skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS and Linux on arm64 and x86_64. Windows on x86_64: `aed-VERSION-x86_64-pc-windows-msvc.zip`.

## Use

`aed skills guide` is a short skill for all of these tools that are installed. More: `aed --help`, then `aed skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
