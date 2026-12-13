# ADR-0010: Requests in progress

## Status

Accepted

## Context

What matters most on some servers is how many downloads run at once. nginx
writes a request to the log only when it ends, and `stub_status` counts all of
nginx.

## Decision

nginx also writes a line when a request starts, from a `mirror` subrequest.
The lines of one request share its `$request_id`:

```text
$msec $connection + $request_id $pid
$msec $connection - $request_id $pid
```

In progress are the requests that have started and not ended.

In the configuration of nginx of
[docs/selected-paths.md](../../docs/selected-paths.md), the subrequest shares
its variables with the request. That is why:

- a `set` keeps the decision of the `map` before the path changes, and the start
  is only written after it: asking for that location from outside selects its
  `access_log` even though it answers 404;
- an `if` with `break` comes first in the `server`, or its rewrite rules would
  run again in the subrequest and change the variables of the request.

- Requests and connections are counted when they start. An end without a known
  start is ignored, so the figure is never negative, and so is a start already
  in progress, as an internal redirect of nginx repeats it.
- The previous format, `$msec $connection`, is still read, and counts at the
  end. The last line decides the format. With the previous one there is no
  figure for the requests in progress, so their panel is hidden. Before any
  line it shows `0`.
- When the session begins, the last 4 MiB of the log are read to find what is
  already in progress. Nothing in them counts as a request, a connection or a
  finished request. The same is done, forgetting what was in progress, when the
  log grows too fast to be read.
- The figure is taken at each reading, as with the active connections, so its
  maximum may miss a peak between two readings.

Some ends never reach the log: nginx is killed, or a line is lost in a
rotation. So that nothing stays in progress forever, after each reading these
are forgotten, without counting them as finished:

- those of a worker that is not running: `/proc/<pid>/comm` does not exist or
  does not start with `nginx`. The name matters because after the machine
  restarts another process may have the same number. Without a readable
  `/proc/1/comm`, which means hidden processes or not Linux, nothing is checked;
- those that started more than 24 hours ago.

At most 65,536 requests are in progress. Past that, a start only counts as a
request.

## Alternatives

- **Showing `accepted` minus finished**: wrong with several requests in one
  connection.
- **Forgetting what was in progress when the log is rotated**: simpler, but
  every long download would vanish from the figure.
- **Checking only that the number of the worker exists**: wrong after the
  machine restarts.

## Consequences

The monitor must run on the machine of nginx, and neither of them in a
container. A location that writes the start and not the end, for
example because it has another `access_log`, shows requests that ended up to
24 hours ago. Two formats mixed in one log make the panel come and go.
