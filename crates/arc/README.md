# arc

Runs commands and moves files on other machines through SSH, for AI agents.

## Install

[With the other tools](../../README.md#install), in one step. Alone: a package of `arc` from the [releases](https://github.com/kumi-agency/tools/releases), with its program in your `PATH`, and then

```sh
mkdir -p ~/.claude/skills/agent-tools && arc skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on Apple silicon, Linux on x86_64 and aarch64. Windows on x86_64: `arc-VERSION-x86_64-pc-windows-msvc.zip`. The same holds for the other machines. `arc node add` installs `arc` there.

## Use

`arc skills guide` is a short skill for all of these tools that are installed. More: `arc --help`, then `arc skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
