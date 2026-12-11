# ADR-0009: Settings

## Status

Accepted

## Context

The sections, the source and the interval change while the monitor runs and
must be remembered.

## Decision

A text file with one `name=value` line for each of `interval`, `source` and
`sections`, read by the parser of the command line. It is
`nginx-monitor/config` inside `XDG_CONFIG_HOME` or, without it, `~/.config`,
and `%APPDATA%` on Windows. The order is defaults, file and command line.

- Other names and invalid values are ignored, also in the other lines.
  The URL and the log path are not read from it, so no text from a file
  reaches the screen.
- A change rewrites only its own line, so what the command line set for one run
  is not saved by accident.
- The new content goes to a temporary file that then replaces the old one, so
  an interrupted write loses nothing. The temporary file is always a new one,
  so a link in its place is never followed. A file that cannot be read as a
  small text is left alone.
- A failed save never stops the program; the menu shows it.

## Alternatives

- **TOML or JSON**: a dependency for three values.
- **Saving on exit**: a signal or a cut session would lose the changes.

## Consequences

Holding an arrow key writes the file on every step. A settings file that is a
link becomes a regular file when saved.
