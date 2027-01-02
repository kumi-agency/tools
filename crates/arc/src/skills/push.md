# arc push

```sh
arc push . linux:@
arc push . linux:api
arc push . linux:api --dry-run
arc push . linux:api --include dist/config.json --exclude 'docs/**'
arc push ./app.toml linux:api/app.toml
```

```text
[linux] /home/build/api: sent 3 files (6.2 KB), deleted 1, 212 unchanged, 2.4 KB on the way, 0.3s
  - tests/old.rs
```

A relative path on the node counts from its workdir. The directory is created if it is missing.

## A directory of its own for each workspace

```sh
arc push . linux:@ && arc run -n linux -C @ -- cargo test
arc push @web linux:@web && arc run -n linux -C @web -- cargo test
arc pull linux:@/target/release/app ./app
```

`@` after `NODE:` or `-C` is a directory there that `arc` picks for the repository or jj workspace around the
current directory, or for the current directory if there is none. `@web` is the one for the directory here that
`ash bind` has given this name.

- It is `arc/web-3f2a91c0` in the workdir of the node: the name of the directory here, and a sum of its path and of
  this machine. So it stays the same for one workspace, with `@` and each of its names, and no other has it. After the
  workspace has moved, it is a new one.
- `@/out` and `@web/out` are paths in it. It works for `arc push`, `arc pull`, and `-C` and `--env-file` of
  `arc run` and `arc start`.
- If there is a real `@web` in the workdir of the node, `arc` stops with 125. `./@web` is always that one.

## Names of directories here

```sh
arc push @web linux:web
arc push @web/docs linux:docs
```

`@web` is the directory here that `ash bind web DIR` has given this name, as in `ard` and `aed`. This
needs `ash` on `PATH`. It works for every path of this machine: also as the target of `arc pull`, and after
`arc run --script` and `arc node add --runner-binary`.

- An unknown name is an error, which lists the others. It is never taken for a path. For a directory
  that is really called `@web`, write `./@web`.
- Names belong to a session of `ash`. If `--session` or `ARC_SESSION` names another one, `arc` looks
  there. It says so if `ash` would find something else here, or stops.

## What is sent

- In a Git repository: the tracked files, and new ones that are not ignored, as they are in the
  worktree. No commit is needed. Files of submodules are included. This needs `git` on `PATH`.
- In a jj workspace without `.git`, such as one of `jj workspace add`: every file that no `.gitignore`
  of the workspace names. One that jj tracks although it is ignored needs `--include`, and one that is
  ignored only in `.git/info/exclude` needs `--exclude`.
- Elsewhere: everything but what a `.gitignore` names, and `target`, `node_modules`, `.venv`,
  `__pycache__`, `.gradle`, `.next`, `.nuxt`, `.tox`, `.mypy_cache`, `.pytest_cache`, `.ruff_cache` and
  `.DS_Store`.
- `--include PATTERN` adds ignored files, and `--exclude PATTERN` leaves files out, both written like a
  line of `.gitignore`. `--exclude` counts more.
- **`.git` and `.jj` are never sent.** A build that asks Git or jj for the commit finds none there.
- Only what has another content is sent, compressed. What is the same is not touched, so nothing is
  built again for it. What is written gets the time of the push.

`arc run` and `arc start` from this workspace name files that another push would send or delete:

```text
[arc] 2 files changed here since the last push to linux: a.rs and b.rs (deleted); to send them: arc push . linux:@
```

- It counts for the directory of the push and what is in it, not for one around it.
- A file that has changed again right after three pushes in a row, such as one that a build here writes, is left out.
- In a repository with very many files, a short command can end before all are looked at. Then there is no such line.

## What is deleted

A file that you have deleted here is deleted there, if an earlier push has written it. Everything else
there stays, such as `target/` or files that somebody has made. So does a file that is still here but is
ignored or excluded now.

## One place for each workspace

A directory on the node belongs to the directory here that was pushed into it last. A push from another
one, such as a second worktree, jj workspace or machine, stops with exit code 125 if it would change
anything there, and names where the files came from. Otherwise the next `arc run` of the other agent
would test your code.

- **Push into `linux:@` instead**, and run your commands there, with `-C @`.
- Use `--force` only if nobody needs the earlier files: the other directory is gone, was renamed, or is
  yours too. From then on the place is yours, and a push from the other side stops.
- If the files are the same, nothing is written, and the place stays with the earlier one.

If somebody has used `--force` since your push, `arc run` and `arc start` from your workspace stop there, too, unless
the files are the same. `arc skills run` says more.

## Conflicts

If a file was changed on the node since the last push, or if there is another one with its name, nothing
is written. The files are listed, with exit code 125. Look at them with `arc pull` or `arc run`, and use
`--force` only if yours are to take their place.

If the connection is lost, no file is half written. Another push completes the rest.

## A single file

`arc push FILE NODE:PATH` sends one file, also one that Git ignores. If PATH is a directory or ends with
`/`, it goes into that. The same rules hold for conflicts, and nothing is deleted. It stops if it would
replace a file from another worktree or jj workspace. One that is new there stays when the directory is
pushed again.

Symbolic links are sent as links. One that leads out of the directory is an error.

On a Windows node, names that Windows cannot have and files that a program there uses stop the push
before anything is written, and the message lists them. Stop the program first. Line ends stay as they
are. From Windows, files that begin with `#!` and programs of Linux or macOS can be executed on the node.

## Arguments and options

{{options}}
