# ard exec

```sh
ard shims ~/.ard/shims              # once, and after an update
ard exec -- bash -c "$COMMAND"      # COMMAND is what the agent wants to run
```

It works with every shell. Only output that goes straight to the caller is changed: what a
pipe, a redirection or a program in COMMAND reads is that of the system command.

The exit code is that of the command, or 127 if there is none and 126 if it cannot run. It is 2
if the stand-ins are missing. What they answer is in `ard skills shims`.

## Arguments and options

{{options}}
