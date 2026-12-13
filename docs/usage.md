# Usage

## Options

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

## Keys

| Key | Action |
|---|---|
| `q`, `Esc`, `Ctrl+C` | quit |
| `space` | pause and resume |
| `←` `→`, `-` `+` | shorten and lengthen the interval |
| `m` | open and close the settings |

## Settings

In the settings, `↑` and `↓` move, `space` or `Enter` change, and `m` or `Esc`
close. They choose the visible sections and the source.

These and the interval are remembered in `~/.config/nginx-monitor/config`
(inside `XDG_CONFIG_HOME` if it is set, and inside `%APPDATA%` on Windows). The
command line prevails, only for that run.

## Colors

Over SSH `auto` usually means 256 colors, because `COLORTERM` is seldom
forwarded; `--color truecolor` gives smoother gradients. `NO_COLOR` turns
colors off in `auto`.

## What the figures count

With `endpoint`, the monitor leaves its own requests out of the rates, and its
own connection out of the active and writing figures. The accepted connections
are those of nginx since it started.
