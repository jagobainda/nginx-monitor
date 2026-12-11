# Interface

The reasons are in [ADR-0004](adr/ADR-0004-interface-design.md).

## Geometry

A cell is about twice as tall as wide, so a square window has about two columns
per row. The layout is chosen from the size in cells:

| Condition, first match wins | Layout |
|---|---|
| narrower than 26 or shorter than 6 | `Terminal too small` notice |
| narrower than 50 or shorter than 24 | Compact: figures only |
| columns / rows ≥ 2.6 | Wide: two columns |
| columns / rows < 1.4 | Tall: one column |
| otherwise | Square, the main design |

Reference sizes: 100×50 and 80×40 square, 60×30 small square, 160×45 and 80×24
wide, 50×60 tall, 30×8 compact.

## Square layout

```text
╭ nginx-monitor ──────────────────────────╮  header, 3 rows
╰─────────────────────────────────────────╯
╭ requests/s ─────────────────────────────╮  40 % of the height
│ figures, then the graph                 │
╰─────────────────────────────────────────╯
╭ connections ───────╮╭ new connections/s ╮  the rest
│ figures, graph,    ││ figures, graph,   │
│ R / W / W bars     ││ dropped           │
╰────────────────────╯╰───────────────────╯
╭ totals ─────────────────────────────────╮  3 rows, 4 below 66 columns
╰─────────────────────────────────────────╯
 q quit   space pause                        1 row
```

Wide puts requests on the left and the other two panels stacked on the right.
Tall stacks the three panels. Header, totals and footer keep their place.

## Content

- **Header**: state (`● CONNECTING`, `● LIVE`, `● PAUSED`, `● DOWN`), URL
  without its query, and interval. When down, a red border, the problem and
  the age of the last valid reading.
- **requests/s**: current, average and maximum of the session.
- **connections**: active now, average and maximum; bars for reading, writing
  and waiting.
- **new connections/s**: current, average and maximum; dropped per second and
  dropped in total.
- **totals**: accepted, handled, requests and requests per connection, counted
  by nginx since it started.

A value that is not known yet is `–`, never `0`. Rates below 100 always have one
decimal.

## Graphs

- Filled braille, two samples per cell, newest on the right.
- The scale goes from zero to the visible maximum and its top is never below
  10. The top of the scale is written on the panel border.
- A zero sample draws one muted dot. A positive one draws at least one dot. A
  missing sample leaves a gap.
- The bars of reading, writing and waiting share the same rule and scale.

## Color

- Background is always the terminal's own.
- Each panel has its own accent in its border and title.
- Figures are bold and bright, labels muted.
- Graphs go from green through yellow to a soft red with height.
- Intense red means an error or dropped connections, nothing else.
- Every color lives in `palette.rs`, with a truecolor and a 256-color value.
  `NO_COLOR` leaves the terminal's default color.
