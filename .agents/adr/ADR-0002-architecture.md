# ADR-0002: Architecture

## Status

Accepted

## Context

Keys must respond during a slow request and the logic must be testable without
a terminal or a network. crossterm 0.29 also has a defect: once the terminal
hangs up, a poll for events spins without returning, and an unrecognized escape
sequence may block it until the next key.

## Decision

Plain structs owned by the main thread, plus a fetch thread and an input thread
that send messages through one channel. The fetch thread waits on a second
channel instead of sleeping, so a new interval or source applies at once. The
crate is a library with a thin binary. There are no traits and no locks.

`Esc` acts after 100 ms without another key. crossterm reports a lone `Esc`
when the bytes of an arrow arrive split, as may happen over SSH, and that would
quit the program.

## Alternatives

- **One thread with a short timeout**: keys freeze during a slow request.
- **Main thread polling crossterm**: simpler by one thread, but the crossterm
  defects would freeze the whole program.
- **Elm architecture or components**: indirection for a single screen.
- **tokio**: see [ADR-0001](ADR-0001-stack.md).

## Consequences

The main loop only waits on the channel, so it always reacts. Threads are not
joined; the process ends when `main` does.
