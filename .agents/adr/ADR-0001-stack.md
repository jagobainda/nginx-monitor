# ADR-0001: Stack

## Status

Accepted

## Context

The program draws one screen and makes about one HTTP request per second. It
must be a small binary without dependencies on the server, built with Rust 1.95.

## Decision

`ratatui` with its `crossterm` backend for the interface, `ureq` without TLS for
HTTP and `ctrlc` for signals. crossterm is used through `ratatui::crossterm`, so
there is a single version of it. Arguments are parsed by hand with the standard
library. `unsafe` is forbidden and warnings are errors through `Cargo.toml`.

## Alternatives

- **tokio and reqwest**: a runtime and a much larger tree for one request per
  second.
- **A raw `TcpStream`**: fewer crates, but URL parsing, chunked bodies and an
  overall deadline would be ours to maintain.
- **clap or lexopt**: not worth a dependency for a few flags.
- **signal-hook**: needs code per platform; `ctrlc` covers `SIGINT`, `SIGTERM`
  and `SIGHUP` on Linux and console events on Windows with one call.

## Consequences

No C code in the dependency tree, so cross compiling needs no C toolchain.
HTTPS is not supported.
