# ADR-0005: Linux build

## Status

Accepted

## Context

The program is developed on Windows, without WSL or Docker, and runs on Ubuntu.

## Decision

Build for `x86_64-unknown-linux-musl` and link with the `rust-lld` bundled with
Rust, set in `.cargo/config.toml`. Release builds optimize for size, use LTO,
strip symbols and abort on panic.

## Alternatives

- **cargo-zigbuild or cross**: need Zig or Docker and bring nothing here.
- **glibc target**: needs a Linux sysroot and ties the binary to a version.

## Consequences

A static binary that runs on any x86_64 Linux. It cannot run on the development
machine, so running it is checked on the server.
