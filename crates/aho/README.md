# aho

Agent handover: shows where the work of a session stands, and keeps its decisions, next steps and notes about code, for AI agents.

## Install

[With the other tools](../../README.md#install), in one step. Alone: a package of `aho` from the [releases](https://github.com/kumi-agency/tools/releases), with its program in your `PATH`, and then

```sh
mkdir -p ~/.claude/skills/agent-tools && aho skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on arm64. Linux on arm64 and x86_64. Windows on x86_64: `aho-VERSION-x86_64-pc-windows-msvc.zip`.

## Use

`aho skills guide` is a short skill for all of these tools that are installed. More: `aho --help`, then `aho skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
