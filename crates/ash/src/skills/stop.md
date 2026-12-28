---
name: ash-stop
description: Stops commands that run in the background, with all processes they have started, with ash stop. Use it to end a server or a build that is no longer needed, to free a port, or before you start a job again under the same name.
---

# ash stop

```sh
ash stop api-srv               # by name
ash stop 12 --grace 20s        # by number, with more time to clean up
ash stop --all                 # everything in the background of this session
```

- Each process is asked to end (SIGTERM), and killed 5 seconds later if it has not. When `ash
  stop` returns, the port is free.
- In a command line, nothing that follows is started any more.
- To stop what has already ended is no error. If a finished command has left processes behind,
  they are ended.
- Without a job, it stops nothing. It fails with 125 and lists those that run.
- To start a job anew, use `ash restart`, which waits until its port is free.
- The logs stay. `ash end` stops everything and forgets the names too.
- It ends nothing that only has the same process number by chance.
- On Windows, a process is asked with Ctrl+Break. One without a console window or a handler for it
  ends at once.

## Daemons and what has to outlive the session

- A daemon starts a session of its own. `ash` finds it by the variable `ASH_RUN`, which every process
  of a command inherits, and ends it like the others. A daemon that ran before is left alone.
- `env -u ASH_RUN COMMAND &` in a text for the shell starts something that goes on: `ash stop`, `ash
  end` and the time limit leave it alone, and `ash status` does not list it. Send its output to a
  file or to `/dev/null`, or it ends half a second after the command.
- That does not work for the command that `ash` itself waits for, for a program that overwrites its
  own variables, such as a server that changes its title, or for the programs of macOS itself, such
  as `/bin/sleep`. On Linux, `env -u ASH_RUN setsid COMMAND` works for all of them.
- A process that has lost all of its variables ends with the others. Once it has left the command, as a
  daemon does, it is out of reach, and so are the programs of macOS itself.

- On Windows, everything that a command has started belongs to it, daemons too, and nothing can leave it.

## Arguments and options

{{options}}
