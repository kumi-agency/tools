---
name: ard-shims
description: Creates stand-ins for sed, cat, head, tail and grep with ard shims, which answer like ard where an agent would read their output. Use it when you set up how the commands of an agent are run, or after an update of ard.
---

# ard shims

```sh
ard shims ~/.ard/shims              # create them, or bring them up to date
ard shims --check ~/.ard/shims      # only check that they are complete and current
```

A stand-in prints like `ard read` where its output goes straight to the caller of
`ard exec`, and runs the system command everywhere else, such as in a pipe, a redirection
or `$(...)`. Nothing outside DIR is changed, and no file that `ard` did not create is
replaced. Run it again after an update; `--check` ends with exit code 2 if that is needed.

The stand-ins do nothing until they are active: see `ard skills exec`, for programs that
let you choose how commands are run, and `ard skills env`, for agents that use `bash -c`.
`ARD_PASSTHROUGH=1` turns them off for one command.

## What is answered

- `sed -n 'Np' FILE`, also `'A,Bp'` and `'A,$p'`
- `cat FILE` and `cat -n FILE`
- `head FILE`, `head -n N FILE`, `head -N FILE`, the same for `tail`, and `tail -n +N FILE`
- `grep` in files or directories, but not `grep -q`, `grep -Z` or `grep -z`. The system's grep
  runs; only long lines and output beyond the budget are cut.

All other forms go to the system command, such as several files for `cat`, and so do files that
are missing, empty or not regular. A binary file is refused with exit code 2. A notebook is
shown as its JSON. The exit code is that of the system command when that ran.

- ARD_MAX_CHARS and ARD_MAX_LINE_LEN hold here, too. A value that is not valid is ignored.
- Commands called by a whole path, or replaced by a function or an alias of the shell, do not
  reach the stand-ins. On macOS, `zsh -l` and `sh -l` have the same effect, but not bash.
- On Windows, they work in Git Bash and for programs that start `cat.exe` and the like.

## Arguments and options

{{options}}
