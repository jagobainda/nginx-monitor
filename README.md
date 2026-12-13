<div align="center">

# nginx-monitor

**A small and pretty terminal monitor for nginx.**

[![Release](https://img.shields.io/github/v/release/jagobainda/nginx-monitor?color=a78bfa)](https://github.com/jagobainda/nginx-monitor/releases/latest)
![Linux x86_64](https://img.shields.io/badge/linux-x86__64-60a5fa)
![Rust](https://img.shields.io/badge/rust-1.95%2B-f97316)

<img src="docs/screenshot.png" alt="nginx-monitor showing requests per second and requests in progress" width="900">

</div>

## What it does

nginx-monitor draws live graphs of your nginx right in the terminal:

- **Everything nginx serves**: requests per second, active connections and
  dropped connections, read from `stub_status`.
- **Only the paths you choose**: requests per second and requests in progress,
  read from a log, for example to follow some downloads.

It is one static binary with nothing else to install on the server, and it
remembers your interval, sections and source between runs.

## Quick start

```sh
curl -fLo ~/.local/bin/nginx-monitor --create-dirs \
  https://github.com/jagobainda/nginx-monitor/releases/latest/download/nginx-monitor-linux-x86_64
chmod +x ~/.local/bin/nginx-monitor
~/.local/bin/nginx-monitor
```

nginx needs a `stub_status` page first: the [installation guide](docs/install.md)
shows how, and how to verify the download.

## Documentation

- [Installation](docs/install.md): configure nginx, download or build.
- [Usage](docs/usage.md): options, keys and settings.
- [Monitor only some paths](docs/selected-paths.md): the log source and
  requests in progress.
