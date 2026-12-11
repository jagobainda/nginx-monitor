# ADR-0006: Terminal restoration

## Status

Accepted

## Context

The terminal must be usable after quitting, a panic, `SIGTERM` or `SIGHUP`, and
no process may stay behind when the SSH session is cut. `ratatui::restore`
prints to standard error when it fails, which panics on a dead terminal, and it
does not show the cursor again.

## Decision

One `restore` function in `main.rs` calls `ratatui::try_restore` and shows the
cursor, ignoring errors. It runs when the loop ends, in the panic hook and in
the `ctrlc` handler. The hook and the handler then exit the process, so they
also cover the fetch and input threads. A drawing error ends the program.

The handler is registered before touching the terminal, and first starts a
thread that exits the process after half a second, in case a stalled terminal
blocks the restoration.

## Alternatives

- **A flag checked by the main loop**: useless if the loop is blocked writing
  to a terminal that no longer reads.
- **`ratatui::run`**: restores through the function that may panic.

## Consequences

A signal always ends the process. If the terminal is stalled, it is left
unrestored.
