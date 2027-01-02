# Development

## Rules

- No comments in code: Rust, scripts, workflows, TOML, queries. `ci/comments.py` checks, `ci/comments.py --fix` removes. Test data in `crates/ard/tests/samples` is exempt.
- Everything a user of a tool needs is in `crates/TOOL/src/skills/*.md`, complete and exact. Options come from their definition in the program. README files stay minimal.
- Every commit message is `update`, without body or trailers. The author has a no-reply address.
- No pull requests, no branches on GitHub. Work in a jj workspace, merge into `main` locally, push `main`.
- Nothing internal in the repository: names, machines, addresses, keys, other projects.

## Layout

- `crates/ard`, `crates/aed`, `crates/ash`, `crates/arc`, `crates/aho`, `crates/aui`: the tools. The others use `ard` as a library, `arc` and `aho` also `ash`, and `aho` also `aed`.
- Shared versions of dependencies are in `[workspace.dependencies]`. Each tool has its own version.
- `ci/plan.py` decides what to test, `ci/TOOL.sh` tests one tool. At the end, `ci/machine.sh upgrade` installs the packages over 0.5.1 and goes back, on Linux and on a Mac.
- If GitHub has no Mac within 15 minutes, `.github/workflows/mac.yml` asks for one again.
- Programs and tests for macOS are built on Linux with `cargo-zigbuild`, a Mac only runs them: `ci/apple.sh`. Packages are built without the cache.
- `aui/probes/macos` is a separate package, which `crates/aui` does not use.
- `crates/aui` is tested by `.github/workflows/aui.yml`, also with the real programs that it calls. It is not in `ci/plan.py` and cannot be released yet.

## jj

```sh
jj git clone --colocate https://github.com/kumi-agency/tools && cd tools
jj config set --repo user.name NAME && jj config set --repo user.email NAME@users.noreply.github.com
jj workspace add ../tools-TASK -r main && cd ../tools-TASK   # start
jj git fetch && jj rebase -b @ -d main                       # take in what is new on main
jj status && jj resolve --list                               # conflicts: edit the files, nothing else to do
jj commit -m update                                          # done
jj git fetch && jj rebase -b @- -d main
jj bookmark set main -r @- && jj git push --bookmark main
cd ../tools && jj workspace forget tools-TASK && rm -r ../tools-TASK
```

If the push is refused, somebody was faster: fetch, rebase and push again.

## Test

Always one tool with `-p`: with the whole workspace, Cargo builds each with features that only another needs.

```sh
cargo fmt --all --check && python3 ci/comments.py && python3 scripts/notices.py --check
cargo clippy --locked -p TOOL --all-targets -- -D warnings
cargo test --locked -p TOOL
```

- After a change of `Cargo.lock`, run `python3 scripts/notices.py`.
- After a change of a library, test the tools that use it, too.
- `ash` needs `ard` and `aed` of `target/debug` on `PATH`, `aho` needs `ard`, `aed`, `ash` and the `aid` of `ash`. `arc` needs `sshd`, `zsh` and `fish`, and `ARC_TEST_ASH` with the path of `ash`.
- CI runs for what is pushed to `main`, on Linux, Windows (`aed`) and macOS. If it fails, repair `main` at once.

## Measure

`bench/bench.py` gives the same tasks to `claude -p` with the usual commands and with `ard skills guide`, checks what comes out and counts the tokens. It uses up the plan or credit of `claude`. The tools have to be on `PATH`.

```sh
python3 bench/bench.py run --times 3 --node NODE    # without --node, not on another machine
python3 bench/bench.py table bench/results/0.5.0.csv
```

- `plain` and `guide` do `bug`, `rename`, `rust`, `many`, `audit`, `sweep`, `node` and `session`: `many` is one check in ten directories, `audit` a question about the code of a whole crate, `sweep` an edit of 54 functions of it, `mend` a given script of `ash eval` with a mistake, only for `guide`, `session` eight steps on two machines, with a compaction in the middle. `cut` and `handover` go on with `long` after a compaction, without and with `aho`.
- In `0.3.0.csv`, `draft` is an earlier wording of the guide, and `short` a summary that leaves out what `ash handover`, the `aho` of that time, shows by a hook. Its runs were subagents, and both arms of `long` went on from the same summaries.
- `tried.csv` has two changes that saved nothing against 0.3.0 (`guide`) and were dropped: a failure of `ash` that brings the function an error names (`function`), and that with `arc run --push DIR` (`push`). Its runs were subagents, too, and `session` went on from a written summary.
- In `0.4.0.csv`, `guide` is 0.4.0, `before` the same without `aho` and the new formats of `ard`, `v030` is 0.3.0 with its own guide, and `mix` is `before` with the guide of 0.3.0. Its runs were subagents that read the task from a file. `session` was cut after four steps and went on from a summary; three more runs of it with 0.3.0 are `session-guide` in `tried.csv`. `rust` spreads from 9,700 to 17,500 in all arms: six runs of `guide` had a median of 16,600, the next six 11,800. Compare it only with runs of the same hour, and with twelve of them.
- In `0.4.1.csv`, `guide` is 0.4.1 and `v040` 0.4.0, each with its own guide, as subagents. `rust` and `session` were not run. The others in `many` are earlier examples of `ash eval`: with `draft`, agents printed too much of the output, with `lines`, they looked for the names of the directories and copied more than they needed, with `loop`, which left out `stdout`, they had to try what a result holds. Agents write what the example shows, so it has to be the whole pattern. That of 0.4.1 is close to the task, which flatters it.
- In `0.5.0.csv`, `guide` is 0.5.0 and `v041` 0.4.1, each with its own guide, as subagents. The first three of `mend` and `audit` and the first two of `sweep` and `many` had a slightly earlier wording, without a memory for files already read. The totals are the same within their spread: 0.5.0 saves nothing on the whole of a task. What changed is what agents write. In `audit` and `sweep`, nobody took `ash eval` or `ard` with 0.4.1, and all wrote a scanner of 1,900 to 3,300 characters in Python; with 0.5.0, all took `ash eval`. In `mend`, agents sent the script of 1,000 characters again with 0.4.1, and all took `--fix` with 50 characters with 0.5.0. What they print to check their work, 5,000 to 8,000 characters, and their thinking cost more than that. It was kept all the same, since scripts that go on after a mistake were asked for. In `mend-guide-6`, another run wrote to the same file in `/tmp`. `rename`, `rust`, `node` and `session` were not run.
- For scripts of 0.5.0, these were left out: `ard run`, since `ash eval` is there; functions for other machines, since `ash.run('arc run -n NODE -- CMD')` has the exit code and errors already; a language of its own for edits, since a function from text to text is JavaScript that agents know; and a short form of what `return` gives, since that is JSON for programs.
- For 0.5.1, a sentence in the guide that `aed apply` is better than a script of one's own was tried with an edit of eight places in four files of Kotlin, six runs each: with and without it, every run took `aed apply`, and the totals were the same. It was dropped.
- Do not run two of `bug` at the same time without a `TMPDIR` of their own: tests of click share a file there.
- What saves nothing is dropped.
- Before a release that changes the guide or an output, run it and add `bench/results/VERSION.csv`.

## Release

1. Set `version` in `crates/TOOL/Cargo.toml` and write `crates/TOOL/release-notes/VERSION.md`.
2. Push `main` and wait until CI has passed for that commit.
3. Run the workflow `Release` with TOOL and `publish`. It tags `TOOL-vVERSION` and publishes the packages that CI has tested.
4. Once every tool in `USES` of `ci/plan.py` is released in the version of its `Cargo.toml`, run it with `tools`. It publishes the list of all packages and `scripts/install.sh` as `tools-vVERSION`, the latest release, from which `arc upgrade` and the address for the installation take everything. The version is in `ci/set.txt`. It has to change whenever one tool does.

A new tool belongs to the installation as soon as it is in `USES`. Its version can be another one, and it is left out where it has no package.
