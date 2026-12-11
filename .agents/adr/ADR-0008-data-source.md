# ADR-0008: Data source

## Status

Accepted

## Context

`stub_status` counts everything nginx serves and cannot be filtered by path. On
some servers only a few paths matter.

## Decision

A second source, `file`: a log that nginx writes for the monitor, with a line
per request, or two to know the [requests in
progress](ADR-0010-requests-in-progress.md). nginx chooses which requests are
logged, so the monitor knows nothing about paths and changing them needs no new
build. The lines have no personal data and nothing a client controls.

- **One source per session.** With `file` everything comes from the log and
  `stub_status` is never asked: mixing both made the figures of all nginx look
  like those of the chosen paths. There are no active, reading, writing,
  waiting or dropped connections then. Changing the source starts a new session
  and ends the pause.
- New connections are the connection numbers not seen before, remembering the
  last 65,536. There is no own request to subtract.
- `accepted` is the sum of new connections since the session began.
- Requests are the new lines, so a session starts at the end of the file. Only
  complete lines count.
- The file stays open and its last line read is remembered. If the file at the
  path no longer has that line in the same place, it is another file, rotated
  or truncated. Then the rest of the open one is read and the new one from its
  beginning, but not before it has something: `logrotate` creates it before
  telling nginx, which keeps writing in the old one.
- A reading after a failure counts what was logged meanwhile, divided by the
  time since the previous valid one: the log, unlike the counters, loses
  nothing.

Safety, as the file may be anything: only regular files are opened, a line is
limited to 128 bytes and a reading to 64 MiB, and nothing read from it is shown.
Past that limit the reading fails and the next one starts at the end. Lines in
another format are not counted, and it is an error if the last one is invalid.

## Alternatives

- **Filtering in the monitor**: needs paths in the log, so personal data and
  text from clients, and a configuration language of its own.
- **Comparing only the size**: misses a rotated file that has already grown past
  the previous position.
- **The number of the file (inode)**: Windows does not have one.
- **Reading `<log>.1` after a rotation**: depends on how it is renamed and
  compressed.
- **`inotify`**: one platform only, and it does not give a rate by itself.

## Consequences

Until the first lines after a rotation, the monitor keeps the old file open.
Lines lost with a truncated file, also with the `copytruncate` of `logrotate`,
are not counted. After nginx restarts its connection numbers start over, so some
new connections may look already seen. A connection that was open when the
session began counts as new with its first request. HTTP/3 gives every request
its own number, so there requests and new connections are the same.
