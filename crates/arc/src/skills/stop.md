---
name: arc-stop
description: Ends jobs on other machines, with everything that they have started, with arc stop. Use it for a server that nobody needs any more, or for a command that hangs, instead of kill or pkill over ssh.
---

# arc stop

```sh
arc stop linux:api-srv linux#12
arc stop linux --all            # every job of this session there
arc stop linux gpu --all        # on both nodes
```

- The job is asked to end, and killed after `--grace`, 5 seconds by default. `arc stop` returns once
  all of its processes are gone.
- To stop a job that has already ended is no error.
- **Jobs of other sessions stay.** `--all` leaves them alone, and to stop one of them by its number or
  name takes `--force`. The message says whose it is: ask before you do that.
- Sessions prevent accidents and protect nothing: whoever can log in to the same account of the node can
  end every job there.
- Ctrl-C on `arc run` or `arc wait` does not stop a job. Only this does.
- The log stays for 7 days.

Exit codes: 0 if they are gone, 125 if a job is unknown or belongs to another session, or if a node does not
answer. Then nothing on that node was stopped, and the message names it. Other nodes are not affected.

## Arguments and options

{{options}}
