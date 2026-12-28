---
name: arc-node
description: Adds, checks, lists and removes the machines that arc works with, with arc node. Use it when a new machine has to be set up for arc, when a program is not found on one, or when something does not work there.
---

# arc node

```sh
arc node add linux build@10.0.0.7 --workdir '~/work' --tag builder
arc node add gpu gpu-01                 # a Host of ~/.ssh/config
arc node ls
arc node refresh linux                  # after a change of PATH there
arc node doctor linux                   # what works, and what does not
arc node rm gpu
```

## Adding a machine

The second argument is what `ssh` is given. Whatever `ssh` can reach from here can be a node. Ports,
keys, jump hosts and the like belong into `~/.ssh/config`. A machine without a public address, behind a NAT,
needs a program that leads there as its `ProxyCommand`, such as `tailcat`:

```text
Host gpu-01
    HostName 10.0.0.8
    Port 2222
    ProxyJump build@10.0.0.7

Host home-box
    ProxyCommand tailcat ADDRESS 22
```

Then `arc node add home home-box` adds it. Such an ADDRESS is a credential by itself: limit who can use it,
with `tailcat --allow`.

`arc` checks one thing after the other, and saves the node only if all are right:

1. `ssh` can log in without a question. `arc` never sees a password or a key, and never accepts an unknown
   host key. If one is needed, it prints the `ssh` command that a person has to run once.
2. The machine runs Linux (x86_64 or aarch64), macOS on Apple silicon, or Windows (x86_64) with its
   OpenSSH server, whatever the shell of the login is there.
3. The same version of `arc` can be installed there, in `~/.local/share/arc/runners/VERSION/`, without
   root. No service stays there, and no port is opened.
4. The variables of the login shell are read, so that programs such as `cargo` are found.
5. A job goes on after the connection is cut. If the system ends everything at the end of a login, jobs
   are started through the user manager of systemd. If that does not help, the message says what an
   administrator can do.

- `--workdir` is the directory there that relative paths count from. Put one with `~` into quotes.
- `--env KEY=VALUE` sets a variable for every command there. **It is kept in plain text in
  `~/.config/arc/nodes.toml`.** Secrets belong into a file of the node, for `--env-file`.
- `--tag` gives the machine a word of your own. Its system and its architecture are tags by themselves.
- A machine with the same system and architecture as this one gets a copy of this `arc`. For another
  one, `arc` downloads the program of its release from GitHub, with `curl` and `tar`, and checks its SHA-256
  sum.
- `--runner-binary PATH` installs this file instead. It is needed for a machine of another kind if this
  `arc` was built from source and is no release. PATH can begin with a name of `ash bind`, as in `@web/arc`.

## A node with Windows

- Windows Server 2025 only lets administrators and the members of its group `OpenSSH Users` log in.
- `arc run --shell` is `cmd /C` there. For PowerShell, use `arc run --script FILE.ps1`, or
  `arc run -n NODE -- powershell -NoProfile -Command '...'`.
- Write paths with `/`, or put those with `\` into quotes, so that your own shell leaves them alone.
- An exit code outside 0 to 255 becomes 1. The first line of the output and `--json` have the real one.
- A login with a key has no password of Windows, so shared folders of the network and passwords that
  Windows keeps, such as those of Git, are out of reach. Nothing can open a window.

## From Windows

- Each call logs in anew, because the `ssh` of Windows cannot keep a connection open for the next one.
- Git Bash turns an argument such as `gpu:/data` into a path of Windows. Write `gpu:data` or `gpu:~/data`,
  or set `MSYS2_ARG_CONV_EXCL='*'`.

## Later

- A newer `arc` installs itself there at its first call. Jobs of the older one go on and can still be
  read and stopped. Two versions can use a machine at the same time. If one finds something that only a
  newer one can read, it says so and leaves it alone.
- An older version is deleted there once it was not used for 7 days and none of its jobs runs.
- `arc node refresh` reads the variables of the login shell again. Use it if a program is not found (127)
  that a login finds.
- `arc node doctor` checks everything above once more, and says for each part whether it is right. The
  exit code is 125 if one is not.
- `arc node rm` only forgets the machine. If jobs still run there or a forward leads there, it stops with
  125, unless you add `--force`. What is installed there stays.

## What is kept

- Here: the nodes in `~/.config/arc/nodes.toml`, and what `arc` knows of forwards and pulls in
  `~/.local/state/arc/`.
- Here: open connections in `/tmp/arc-UID/`, for two minutes after the last call. If `~/.ssh/config` has a
  `ControlPath` for the machine, `arc` uses that instead.
- There: the programs in `~/.local/share/arc/runners/`, and in `~/.local/state/arc/` the logs and records of
  jobs, for 7 days after their end, and lists of what was pushed. Only the user of the account can read them.
- `arc` sends nothing anywhere else.

## Arguments and options

{{options}}
