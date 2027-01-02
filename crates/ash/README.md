# ash

Runs commands in one or several directories with bounded output, for AI agents. Not the Almquist shell.

## Install

[With the other tools](../../README.md#install), in one step. Alone: a package of `ash` from the [releases](https://github.com/kumi-agency/tools/releases), with its program in your `PATH`, and then

```sh
mkdir -p ~/.claude/skills/agent-tools && ash skills guide > ~/.claude/skills/agent-tools/SKILL.md
```

macOS on Apple silicon, Linux on x86_64 and aarch64. Windows on x86_64: `ash-VERSION-x86_64-pc-windows-msvc.zip`. Where the system has another `ash`, as Alpine does, put this one behind it on `PATH`.

## Use

`ash skills guide` is a short skill for all of these tools that are installed. More: `ash --help`, then `ash skills COMMAND`.

## License

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](../../LICENSE), with [code by others](THIRD-PARTY-LICENSES).
Pull requests are not accepted.
