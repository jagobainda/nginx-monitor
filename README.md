# nginx-monitor

A small and pretty terminal monitor for nginx: requests per second, connections
and dropped connections of everything it serves, or requests per second and
requests in progress of only the paths you choose. One static binary, nothing
else to install on the server.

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
| `--source SOURCE` | where everything is read from, `endpoint` or `file` | `endpoint` |
| `--log PATH` | log of the `file` source | `/var/log/nginx/nginx-monitor.log` |
| `--interval SECONDS` | pause between readings, 0.1 to 3600 | `1` |
| `--sections LIST` | sections shown: `requests`, `connections` (or requests in progress), `new-connections` | all, separated by commas |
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

With `endpoint`, the monitor leaves its own requests out of the rates, and its
own connection out of the active and writing figures. The accepted connections
are those of nginx since it started.

## Monitor only some paths

`stub_status` counts everything nginx serves. To follow only some paths, for
example some downloads, let nginx write a log with just those requests and run:

```sh
nginx-monitor --source file
```

Everything then comes from the log, and `stub_status` is not needed. nginx
writes one line when a request starts and another when it ends, so the monitor
knows how many are in progress.

Choose the paths in the `http` block, for example in
`/etc/nginx/conf.d/00-nginx-monitor.conf`:

```nginx
log_format nginx_monitor_start '$msec $connection + $request_id $pid';
log_format nginx_monitor '$msec $connection - $request_id $pid';

map $request_filename $nginx_monitor_log {
    default 0;
    ~^/var/www/games/private/ 0;
    ~^/var/www/games/ 1;
}

access_log /var/log/nginx/nginx-monitor.log nginx_monitor if=$nginx_monitor_log;
```

In each `server` that serves them, put this, with the `if` before anything
else:

```nginx
if ($uri = /_nginx_monitor_start) { break; }

location = /_nginx_monitor_start {
    internal;
    log_subrequest on;
    access_log /var/log/nginx/nginx-monitor.log nginx_monitor_start if=$nginx_monitor_now;
    return 204;
}
```

And in each `location` that serves them, this:

```nginx
set $nginx_monitor_now $nginx_monitor_log;
mirror /_nginx_monitor_start;
mirror_request_body off;
```

Then check it and reload nginx as above. Some details matter:

- In the `map`, the first expression that matches decides.
- `nginx.conf` must already have an `access_log` of its own, or this one would
  replace the default log.
- An `access_log` inside a `server` or a `location` replaces the inherited ones,
  so repeat the last line of the `http` block next to each one that serves those
  paths or their `error_page`, and in place of each `access_log off`. Without
  it requests start and never end.
- The `set` must be in the `location` that serves the file, and repeated in the
  ones nested in it: it decides with the path of the request before the `mirror`
  changes it. The start is written only after it, so asking for
  `/_nginx_monitor_start` from outside writes nothing.
- Do not add `buffer`, which delays the lines.
- Your user must be able to read the log, usually by being in the `adm` group.

The monitor must run on the machine of nginx, and neither of them in a container:
it forgets the requests of a worker that is no longer running, and those that
started more than 24 hours ago.

### Without the requests in progress

A simpler log, with nothing in the `server` or `location` blocks, also works:

```nginx
log_format nginx_monitor '$msec $connection';
```

The `map` and the `access_log` are the same. A request is then counted when it
ends, so a long download counts at its end, and there is no panel of requests in
progress.
