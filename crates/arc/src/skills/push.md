---
name: arc-push
description: Copies what has changed in a local directory, or a single file, to another machine with arc push, without what Git ignores. Use it before you build or test on another machine, instead of scp or rsync.
---

# arc push

```sh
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

## Names of directories

```sh
arc push @web linux:web
arc push @web/docs linux:docs
```

`@web` is the directory here that `ash bind web DIR` has given this name, as in `ard` and `aed`. This
needs `ash` on `PATH`. It works for every path of this machine: also as the target of `arc pull`, and after
`arc run --script` and `arc node add --runner-binary`.

- An unknown name is an error, which lists the others. It is never taken for a path. For a directory
  that is really called `@web`, write `./@web`.
- Only paths of this machine have names. After `NODE:`, `@web` is a path of the node like any other.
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

## What is deleted

A file that you have deleted here is deleted there, if an earlier push has written it. Everything else
there stays, such as `target/` or files that somebody has made. So does a file that is still here but is
ignored or excluded now.

## One place for each workspace

A directory on the node belongs to the directory here that was pushed into it last. A push from another
one, such as a second worktree, jj workspace or machine, stops with exit code 125 if it would change
anything there, and names where the files came from. Otherwise the next `arc run` of the other agent
would test your code.

- **Push into a place of your own instead**, such as `linux:api-fix`, and run your commands there:
  `arc run -n linux -C api-fix -- cargo test`.
- Use `--force` only if nobody needs the earlier files: the other directory is gone, was renamed, or is
  yours too. From then on the place is yours, and a push from the other side stops.
- If the files are the same, nothing is written, and the place stays with the earlier one.

`arc run` does not look at this. It runs what is there, also if somebody has used `--force` since your
push.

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
