# ADR-0008: Data source

## Status

Accepted

## Context

`stub_status` counts everything nginx serves and cannot be filtered by path. On
some servers only a few paths matter.

## Decision

A second source, `file`: a log that nginx writes for the monitor, with one
`$msec $connection` line per request. nginx chooses which requests are logged,
so the monitor knows nothing about paths and changing them needs no new build.
The line only has numbers: no personal data and nothing a client controls.

- Requests are the new lines. New connections are the connection numbers not
  seen before, remembering the last 65,536. The own polls are not in the log,
  so nothing is subtracted.
- `accepted` is the sum of new connections since the session began.
- Active and dropped connections keep coming from the endpoint, for all nginx,
  and are marked as such. Each half fails and recovers on its own.
- Reading starts at the end of the file. Only complete lines count. A file
  shorter than the position already read has been rotated or truncated and is
  read from its beginning.
- The file is opened on every reading and only the position is remembered,
  which is the same on Linux and Windows.
- A reading after a failure counts what was logged meanwhile, divided by the
  time since the previous valid one: the log, unlike the counters, loses
  nothing.
- The endpoint is polled before reading the log, in the same thread, so both
  share one instant. A slow endpoint therefore delays the log by up to its
  deadline, without distorting the rates.
- Changing the source starts a new session and ends the pause.

Safety, as the file may be anything: only regular files are opened, a line is
limited to 64 bytes and a reading to 64 MiB, and nothing read from it is shown.
Past that limit the reading fails and the next one starts at the end. Lines in
another format are not counted, and it is an error if the last one is invalid.

## Alternatives

- **Filtering in the monitor**: needs paths in the log, so personal data and
  text from clients, and a configuration language of its own.
- **Keeping the file open**: needs to detect rotation by inode, which Windows
  does not have.
- **`inotify`**: one platform only, and it does not give a rate by itself.

## Consequences

nginx writes a request when it ends, so a long download counts at its end.
Lines written between the last reading and a rotation are lost, and a rotated
file that has already grown past the previous position is not detected. After
nginx restarts its connection numbers start over, so some new connections may
look already seen. A connection that was open when the session began counts as
new with its first request. HTTP/3 gives every request its own number, so there
requests and new connections are the same.
