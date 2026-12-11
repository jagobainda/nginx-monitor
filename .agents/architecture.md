# Architecture

One crate: a library with all the logic and a thin binary. The reasons are in
[ADR-0002](adr/ADR-0002-architecture.md).

## Modules

| Module | Responsibility | May depend on |
|---|---|---|
| `main.rs` | Terminal setup and restoration, threads, event loop | everything |
| `args.rs` | Options: command line parsing and validation | std, `ureq::http::Uri` |
| `config.rs` | Settings file: location, reading and saving | `args` |
| `status.rs` | `stub_status` snapshot and its parser | std |
| `log.rs` | Incremental reader of the nginx log and its requests in progress | std |
| `metrics.rs` | Rates, averages, maxima, history and session state | `args`, `status`, `log` types |
| `fetch.rs` | HTTP request, error messages, polling loop | `args`, `status`, `log`, `metrics`, ureq |
| `palette.rs` | Color mode detection and every color used | `args`, ratatui styles |
| `graph.rs` | Filled braille graph widget | `palette`, ratatui |
| `ui.rs` | Layout selection and panels | `args`, `metrics`, `palette`, `graph`, ratatui |
| `menu.rs` | Settings menu | `args`, `palette`, `ui`, ratatui |

`args`, `status` and `metrics` never touch the terminal, the network, the disk
or the clock: time always arrives as an argument. `ui` only reads state.

## Threads

Three threads. Every thread sends to main through one `std::sync::mpsc`
channel; main sends the changes of interval and source to the fetch thread
through another:

- **Fetch** polls the endpoint or, with the `file` source, reads the log. It
  sends the result with the instant it arrived and waits for the interval or
  for a change. One request in flight by construction.
- **Input** blocks on the next terminal event and forwards it.
- **Main** owns all the state, applies each message and redraws. It also wakes
  up without messages so the age of the last reading stays current. It writes
  the settings file when a setting changes.

Nothing is joined: leaving `main` ends the process even during a slow request.
