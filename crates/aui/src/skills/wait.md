# aui wait

```sh
aui wait
aui wait h7k2m --timeout 10m
```

Waits for the answer to the latest handoff of the target, or to the one with the ID.

- Exit code 0: accepted. 10: rejected; `comment` says what is wrong. 75: no answer yet, call it again. 1: taken back or
  expired.
- The screen as it is now follows, with the numbers to go on with, since the person may have changed it.
- It can be called again after an answer, for 7 days.

## Arguments and options

{{options}}
