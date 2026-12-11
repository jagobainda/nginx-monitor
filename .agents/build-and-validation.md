# Build and validation

Every change must pass, from the repository root:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Before a release, also:

```sh
cargo build --release
cargo build --release --target x86_64-unknown-linux-musl
cargo audit
rust-analyzer diagnostics .
```

The Linux target is installed with `rustup target add x86_64-unknown-linux-musl`
and links with the `rust-lld` bundled with Rust. The result must be a static
ELF: no `PT_INTERP` header and no `DT_NEEDED` entry. See
[ADR-0005](adr/ADR-0005-linux-build.md).

## Navigating the code

Claude agents use the `LSP` tool (load it with `ToolSearch` if it is deferred)
for definitions, references, types and diagnostics instead of text search. Any
other agent runs `rust-analyzer diagnostics .`. Both need a valid `Cargo.toml`.
