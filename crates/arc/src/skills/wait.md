# arc wait

```sh
arc wait linux#12
arc wait linux#12 gpu:train --timeout 100s
arc wait linux --request 3f9c0d41...            # a job of which you never saw the number
```

- The output and the exit code are those that `arc run` would have had.
- It returns after 110 seconds with exit code 75 if the job still runs, and the job goes on. Call it
  again, or do something else meanwhile. `--timeout` sets another limit.
- It can be called as often as you like, from any session, and for 7 days after the end of a job.
- If the connection is lost, it tries for 10 seconds to get it back.
- With `--request`, exit code 125 says that the command was never started, so it can be run again.
- Several jobs are waited for at the same time, also on several nodes. The last lines say which of them have
  failed or still run. The exit code is that of the first failure in the order given. If none has failed, it
  is 125 if a node does not answer, and otherwise 75 if a job still runs.

## The fields of a job

With `--json`, `data` of `arc run`, `start` and `wait` has the `exit_code` of the call and `results` with
one object for each job. If a node did not answer, `retry` has the words of a command for it, and
`retry_needs_input` is `true` if that needs the same input again. If files here changed since the push, `not_pushed`
has objects with `nodes`, `files` (at most 20), their `count`, and a command for each node in `push`. In a result:

- `node`, `run` (the number), `job` (the name), `request`, `dir`, `exit_code`, `signal` and `duration_ms`.
- `mismatch`, as `1 test failed`, if the command itself returned 0 all the same.
- `status`: `exited`, `timeout`, `signaled`, `spawn_error`, `stopped`, `cancelled` (by
  `arc run --fail-fast`), `output_limit`, `lost` or `running`. If nothing was run, it is `unreachable`,
  `not_started` or `error`, and if nobody knows, `connection_lost`.
- `output` as it would be shown, with `truncated`, `omitted_lines`, `error_lines` and `error_lines_shown`.
- Only if there is something to say: `failed_tests`, `notes`, `silent_ms` (time without output) and
  `next_line`. After `arc start` with a condition, `ready`.

`arc log` has the same fields right in `data`.

## Arguments and options

{{options}}
