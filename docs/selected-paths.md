# Monitor only some paths

`stub_status` counts everything nginx serves. To follow only some paths, for
example some downloads, let nginx write a log with just those requests and run:

```sh
nginx-monitor --source file
```

Everything then comes from the log, and `stub_status` is not needed. nginx
writes one line when a request starts and another when it ends, so the monitor
knows how many are in progress.

## Configure nginx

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

Then check it and apply it:

```sh
sudo nginx -t && sudo systemctl reload nginx
```

## Details that matter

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

## Without the requests in progress

A simpler log, with nothing in the `server` or `location` blocks, also works:

```nginx
log_format nginx_monitor '$msec $connection';
```

The `map` and the `access_log` are the same. A request is then counted when it
ends, so a long download counts at its end, and there is no panel of requests in
progress.
