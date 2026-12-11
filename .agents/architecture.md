# Architecture

One crate: a library with all the logic and a thin binary. The reasons are in
[ADR-0002](adr/ADR-0002-architecture.md).

## Modules

| Module | Responsibility | May depend on |
|---|---|---|
| `main.rs` | Terminal setup and restoration, threads, event loop | everything |
| `args.rs` | Command line parsing and validation | std, `ureq::http::Uri` |
| `status.rs` | `stub_status` snapshot and its parser | std |
| `metrics.rs` | Rates, averages, maxima, history and session state | `status` |
| `fetch.rs` | HTTP request, error messages, polling loop | `status`, ureq |
| `palette.rs` | Color mode detection and every color used | `args`, ratatui styles |
| `graph.rs` | Filled braille graph widget | `palette`, ratatui |
| `ui.rs` | Layout selection and panels | `metrics`, `palette`, `graph`, ratatui |

`args`, `status` and `metrics` never touch the terminal, the network or the
clock: time always arrives as an argument. `ui` only reads state.

## Threads

Three threads and one `std::sync::mpsc` channel:

- **Fetch** polls the endpoint, sends the result with the instant it arrived,
  and sleeps the rest of the interval. One request in flight by construction.
- **Input** blocks on the next terminal event and forwards it.
- **Main** owns all the state, applies each message and redraws. It also wakes
  up without messages so the age of the last reading stays current.

Nothing is joined: leaving `main` ends the process even during a slow request.
