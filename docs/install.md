# Installation

## 1. Configure nginx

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

To follow only some paths instead, skip this step and see
[Monitor only some paths](selected-paths.md).

## 2. Download

On any x86_64 Linux server:

```sh
curl -fLO https://github.com/jagobainda/nginx-monitor/releases/latest/download/nginx-monitor-linux-x86_64
curl -fLO https://github.com/jagobainda/nginx-monitor/releases/latest/download/nginx-monitor-linux-x86_64.sha256
sha256sum -c nginx-monitor-linux-x86_64.sha256
install -D -m 755 nginx-monitor-linux-x86_64 ~/.local/bin/nginx-monitor
```

### Or build it

With Rust 1.95 or later, on Windows or Linux:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
```

## 3. Run

```sh
~/.local/bin/nginx-monitor
```

The [usage guide](usage.md) lists the options and the keys.
