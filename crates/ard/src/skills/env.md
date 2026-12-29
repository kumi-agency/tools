# ard env

Before you start the agent, in the same shell:

```sh
ard shims ~/.ard/shims              # once, and after an update
eval "$(ard env ~/.ard/shims)"
```

This sets `BASH_ENV`, so other shells than bash are not covered. No file is changed, and it
ends with the shell. If the agent also reads the output of its own `bash -c` calls, use
`ard exec` instead: the two cannot be told apart.

## Arguments and options

{{options}}
