---
name: arc-start
description: Starts a command on another machine that goes on until it is stopped, such as a server, a watcher or a training run, with arc start, and can wait until a port, an address or a line of output shows that it is ready. Use it instead of nohup, tmux, screen or COMMAND & over ssh.
---

# arc start

```sh
arc start linux:api-srv -C api --wait-port 3000 -- npm run dev
arc start gpu:train --script ./train.sh
arc log linux:api-srv --tail 30
arc stop linux:api-srv
```

```text
[linux] #13 /home/build/api running (1.2s)
[arc] ready after 1.2s (pid 48210)
listening on 3000
```

The node and a name come first, and then the command in the same forms as for `arc run`, with the
same `-C`, `--script` and `--env-file`.

**It has no time limit, and nothing ends it but `arc stop`, its own end or a restart of the machine.**
So stop what nobody needs any more. After a restart of the machine, it does not start again.

## When it is ready

All of this is looked at on the node.

- `--wait-port 3000` waits until something accepts connections there. If the port is in use before,
  nothing is started.
- `--wait-http http://127.0.0.1:3000/health` waits until this address answers with 2xx or 3xx. Only
  `http://` on `127.0.0.1`, `localhost` or `[::1]` of the node is possible.
- `--wait-pattern REGEX` waits for a line of the output that matches.
- With several, all of them have to be true. `--wait-timeout` limits the time, 30 seconds by default.
- With none, `arc` only looks for a moment whether the command ends right away.

Exit codes: 0 if it runs, and is ready if you have asked for that; 75 if it runs but was not ready in
time, or if the connection was lost, and then the `arc wait` command that is printed tells what has
become of it; that of the command if it has ended, or 1 instead of 0 if it has ended before it was ready; 125
if nothing was started.

To open its port in a program of this machine, use `arc forward -n linux 3000`.

## Names

Lowercase letters, digits, `-` and `_`, with at least one letter. `arc log`, `wait`, `stop` and `status`
take `linux:api-srv` or `linux#13`. A name counts for the whole node: if a job of any session still runs
under it, nothing is started. Afterwards it can be used again, and then stands for the new job.

A log of more than 50 MB begins anew, and one older part is kept next to it. The numbers of lines go
on.

## Arguments and options

{{options}}
