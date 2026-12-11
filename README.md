# nginx-monitor

A small and pretty terminal monitor for the live data of nginx `stub_status`:
requests per second, connections, dropped connections and totals. One static
binary, nothing else to install on the server.

## Configure nginx

Add a local server with `stub_status`, for example in
`/etc/nginx/conf.d/status.conf`:

```nginx
server {
    listen 127.0.0.1:8080;

    location = /nginx_status {
        stub_status;
        access_log off;
        allow 127.0.0.1;
        deny all;
    }
}
```

Then check it and apply it:

```sh
sudo nginx -t && sudo systemctl reload nginx
curl http://127.0.0.1:8080/nginx_status
```

## Install

On any x86_64 Linux server:

```sh
curl -fLO https://github.com/jagobainda/nginx-monitor/releases/latest/download/nginx-monitor-linux-x86_64
curl -fLO https://github.com/jagobainda/nginx-monitor/releases/latest/download/nginx-monitor-linux-x86_64.sha256
sha256sum -c nginx-monitor-linux-x86_64.sha256
install -D -m 755 nginx-monitor-linux-x86_64 ~/.local/bin/nginx-monitor
```

To build it instead, with Rust 1.95 or later on Windows or Linux:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

## Use

```sh
~/.local/bin/nginx-monitor
```

| Option | Meaning | Default |
|---|---|---|
| `--url URL` | `stub_status` page, `http://` only | `http://127.0.0.1:8080/nginx_status` |
| `--interval SECONDS` | pause between readings, 0.1 to 3600 | `1` |
| `--color MODE` | `auto`, `truecolor` or `256` | `auto` |
| `--help` | show the help | |
| `--version` | show the version | |

| Key | Action |
|---|---|
| `q`, `Esc`, `Ctrl+C` | quit |
| `space` | pause and resume |

Over SSH `auto` usually means 256 colors, because `COLORTERM` is seldom
forwarded; `--color truecolor` gives smoother gradients. `NO_COLOR` turns
colors off in `auto`.

The monitor leaves its own requests out of the rates, and its own connection
out of the active and writing figures. The totals are those of nginx since it
started.
