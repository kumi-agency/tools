# arc upgrade

```sh
arc upgrade            # these tools here, their guide for agents, and the runners of all nodes
arc upgrade gpu        # the tools that gpu has for its own use
arc upgrade --back     # the version before this one
```

The first time, and from any version before 0.6.0, where `arc` has no such command:

```text
curl -fsSL https://github.com/kumi-agency/tools/releases/latest/download/install.sh | sh
```

- All tools change at once or not at all. Each package is downloaded, compared with its SHA-256 sum and tried
  before anything is replaced. If that fails, the exit code is 125, and what was there goes on.
- Jobs that run go on. Names, notes, logs and what `aed undo` needs stay, also with `--back`.
- It writes the guide into `~/.claude/skills/agent-tools/`, and renews `~/.ard/shims` if that is there. Agents read a
  new guide in new sessions.
- Nodes get the new runner. If one does not answer, it gets that at the next call.
- `arc upgrade NODE` is for a machine that also has these tools in its own `~/.local/bin`. It downloads them
  there itself. Do that on each such machine, or call `arc upgrade` there.
- `--back` needs no network. Called twice, it is the newer version again. A version before 0.6.0 has no `arc upgrade`:
  from there, use the line above.
- `--to VERSION` installs that version, from 0.6.0 on.
- `--from PLACE` takes the packages from a directory or an address of your own, with the files of the releases in
  `latest/download/` and `download/TOOL-vVERSION/`.
- There is no `arc upgrade` on Windows, here or for a node. Nodes with Windows get the new runner all the same.

## What is kept

- The programs of each version in `~/.local/share/agent-tools/VERSION/`, `current` as a link to the one in use, and
  links to its programs in `~/.local/bin/`. The one before stays, older ones are deleted 7 days after their last
  use. Programs that were in `~/.local/bin/` before are kept in the same way.

## Arguments and options

{{options}}
