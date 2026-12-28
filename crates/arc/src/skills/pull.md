---
name: arc-pull
description: Copies a file or a directory from another machine to this one with arc pull. Use it to get a build result, a report or a log file, instead of scp or rsync.
---

# arc pull

```sh
arc pull linux:api/target/release/app ./app
arc pull linux:api/reports ./reports
arc pull linux:web/reports @web/reports                # into a directory with a name of ash bind
```

- A relative path on the node counts from its workdir.
- A file goes to the path that you give, or into it if that is a directory. Of a directory, what is in
  it goes into the one that you give.
- `@web` works as in `arc push`: an unknown name is an error, and no directory is made for it.
- Everything at the path is copied, also what Git ignores there. Files can be executed here if they can
  there.
- What is here with the same content is not sent again.
- If there is another file with the same name here, nothing is written, and the files are listed, with
  exit code 125. One that an earlier `arc pull` has written and nobody has changed since is replaced.
  `--force` replaces all.
- No file here is ever deleted.
- For the output of a job, use `arc log`: there is no need to pull a file.

## Arguments and options

{{options}}
