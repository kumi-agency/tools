---
name: arc-forward
description: Lets a port of this machine lead to a port of another one with arc forward, and keeps it open in the background. Use it instead of ssh -L to open a development server, a database or a dashboard that runs on a remote machine in local tools or a browser.
---

# arc forward

```sh
arc forward -n linux 3000                    # localhost:3000 here is localhost:3000 there
arc forward -n linux 13000:3000              # port 13000 here
arc forward -n linux 0:3000                  # any port here that is free, which is printed
arc forward -n linux 5432:db.internal:5432   # a host that the node can reach
arc forward --list
arc forward --stop 3000
arc forward --stop --all                     # those of this session
```

```text
[arc] 127.0.0.1:3000, [::1]:3000 -> linux localhost:3000
[arc] It stays until it is stopped: `arc forward --stop 3000`
```

- The command returns at once. The port stays open in the background until it is stopped, or until this
  machine restarts. Stop it when you are done.
- If the network is gone for a while, open connections end, and new ones work again as soon as it is
  back. There is nothing to start again.
- If nothing listens on the node yet, `arc` says so, and the port works as soon as something does. When a
  connection fails, `arc forward --list` has the reason.
- If the port here is taken, nothing is opened, with exit code 125. The same call twice is no error.
- **Only this machine can use the port.** `--listen ADDRESS` opens it at another address of this machine,
  and then everybody who can reach that address can use it.
- The way there is the login of `ssh`. The ssh server of the node can forbid it, with `AllowTcpForwarding no`.
- The other direction, a port of the node that leads here, is not possible.

## Arguments and options

{{options}}
