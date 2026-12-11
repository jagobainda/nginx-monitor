# nginx-monitor

A small and pretty terminal monitor for the live data of nginx `stub_status`:
requests per second, connections and dropped connections, for all of nginx or
only for the paths you choose. One static binary, nothing else to install on
the server.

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
| `--source SOURCE` | where requests are read from, `endpoint` or `file` | `endpoint` |
| `--log PATH` | log of the `file` source | `/var/log/nginx/nginx-monitor.log` |
| `--interval SECONDS` | pause between readings, 0.1 to 3600 | `1` |
| `--sections LIST` | sections shown: `requests`, `connections`, `new-connections` | all, separated by commas |
| `--color MODE` | `auto`, `truecolor` or `256` | `auto` |
| `--help` | show the help | |
| `--version` | show the version | |

| Key | Action |
|---|---|
| `q`, `Esc`, `Ctrl+C` | quit |
| `space` | pause and resume |
| `←` `→`, `-` `+` | shorten and lengthen the interval |
| `m` | open and close the settings |

In the settings, `↑` and `↓` move, `space` or `Enter` change, and `m` or `Esc`
close. They choose the visible sections and the source. These and the interval
are remembered in `~/.config/nginx-monitor/config` (inside `XDG_CONFIG_HOME` if
it is set, and inside `%APPDATA%` on Windows); the command line prevails, only
for that run.

Over SSH `auto` usually means 256 colors, because `COLORTERM` is seldom
forwarded; `--color truecolor` gives smoother gradients. `NO_COLOR` turns
colors off in `auto`.

The monitor leaves its own requests out of the rates, and its own connection
out of the active and writing figures. The accepted connections are those of
nginx since it started.

## Monitor only some paths

`stub_status` counts everything nginx serves. To count only some paths, let
nginx write a log with just those requests, for example in
`/etc/nginx/conf.d/00-nginx-monitor.conf`:

```nginx
log_format nginx_monitor '$msec $connection';

map $request_filename $nginx_monitor_log {
    default 0;
    ~^/var/www/games/private/ 0;
    ~^/var/www/games/ 1;
}

access_log /var/log/nginx/nginx-monitor.log nginx_monitor if=$nginx_monitor_log;
```

The first expression that matches decides. Check that `nginx.conf` already has
an `access_log` of its own, or this one would replace the default log. An
`access_log` inside a `server` or a `location` replaces the inherited ones, so
repeat the last line next to each one that serves those paths. Do not add
`buffer`, and make sure that your user can read the log, usually by being in
the `adm` group. Check it and reload nginx as above, and then run:

```sh
nginx-monitor --source file
```

Requests and new connections now come from the log, and `accepted` counts the
connections of the session. The connections panel and the dropped connections
are still those of all nginx. nginx writes a request when it ends, so a long
download counts at its end.
