# ADR-0003: Metrics

## Status

Accepted

## Context

`stub_status` gives instant values and counters since nginx started. Polling it
changes it: the answer already counts the monitor's own connection and request.
What a log gives instead is in [ADR-0008](ADR-0008-data-source.md).

## Decision

- Each poll sends `Connection: close`, so it costs exactly one connection and
  one request. One is subtracted from the increase of both counters, and one
  from the active and writing connections.
- A rate is the increase divided by the time measured between the arrival of
  two consecutive valid readings.
- The interval is the pause between an answer and the next request, so a
  reading never spans less than one interval. Changing it moves the next
  request to the last answer plus the new interval, however often it changes.
  Subtracting the time of the request would divide the increase after a slow
  answer by almost nothing.
- The first reading only sets a baseline. A failed poll or a counter going
  backwards discards it, because it is unknown how many own requests nginx
  counted or nginx has restarted. The next reading sets a new one.
- The average weighs each rate by its duration. The maximum is the highest
  rate between two readings. The average of the active connections, or of the
  requests in progress, is the mean of its readings.
- A failed poll leaves a gap in the graphs and keeps the last valid figures.
- Accepted connections are shown as nginx reports them, since nginx started.
- Pausing freezes a copy of the state; polling goes on, so nothing is lost.

## Alternatives

- **Keep-alive**: nginx would count a new connection only sometimes, so the
  correction would be a guess.
- **Dividing by the nominal interval**: wrong whenever a request is slow.
- **Stopping the polls while paused**: would need another special case and
  lose the session average.

## Consequences

Figures read with `curl` are one above those of the monitor for active and
writing, because `curl` counts itself. A restart whose counters have already
passed the previous ones cannot be detected.
