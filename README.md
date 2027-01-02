# tools

Command-line tools for AI agents. The documentation is in the programs: `TOOL skills guide` for all of them, `TOOL --help`, then `TOOL skills COMMAND`.

- [ard](crates/ard): read and search code, history, documents and logs
- [aed](crates/aed): edit files by exact text
- [ash](crates/ash): run commands
- [arc](crates/arc): run commands and move files on other machines
- [aho](crates/aho): agent handover: show where the work stands, and keep decisions, steps and notes about code
- [aui](crates/aui): look at and operate apps on the desktop, iOS simulators and Android, and let a person accept or reject the result

## Install

From 0.6.0 on, all at once, on macOS with Apple silicon and on Linux:

```sh
curl -fsSL https://github.com/kumi-agency/tools/releases/latest/download/install.sh | sh
```

It puts the programs into `~/.local/bin` and a guide for agents into `~/.claude/skills/agent-tools`. Later, `arc upgrade` renews them, and `arc upgrade --back` goes back. For Windows, and for one tool alone, there are packages among the [releases](https://github.com/kumi-agency/tools/releases).

Development: [AGENTS.md](AGENTS.md)

Copyright (C) 2026 kumi.agency. Open source, [AGPL-3.0-only](LICENSE). Pull requests are not accepted.
