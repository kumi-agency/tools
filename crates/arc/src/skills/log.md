---
name: arc-log
description: Prints the output of a job on another machine, as a whole, a range of lines or the last lines, with arc log. Use it whenever arc run has left out lines that you need, or to see what a server prints, instead of running the command again or logging in to read a file.
---

# arc log

```sh
arc log linux#12:22-240         # these lines of job 12
arc log linux#12 --tail 50      # its last 50 lines
arc log linux#12                # all of it, cut in the same way as by arc run
arc log linux:api-srv:241-      # what has come after line 240, as of a server
arc log linux#12 --raw | grep PATTERN
```

- The lines are cut on the node, so only what you ask for travels.
- The numbers of lines are those in `[arc: lines 22-240 left out]`.
- Of a job that still runs, the last 20 lines are shown, and a command such as `arc log linux#12:241-`
  for what comes later. If nothing is new, it says so, with exit code 0.
- A range prints up to 30000 characters, or `--max-chars`. If there is more, the last line has the
  command that goes on.
- `--raw` prints the log as the command has written it, without any limit.
- Values from files of `--env-file` are shown as `***`.
- The exit code is 0 if there is such a log, whatever the result of the job was, and 125 otherwise.
- Logs are kept for 7 days after the end of a job, in `~/.local/state/arc/` of the node. Any session can
  read them, but no other user of the node.
- **A log has every secret that the command has printed**, also those of `--env-file`, and the record of
  the job has the whole command.
- Where `#` begins a comment, as in some shells after a space, `linux:12` means the same as `linux#12`.

## Arguments and options

{{options}}
