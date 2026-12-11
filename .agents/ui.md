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
╭ nginx-monitor · endpoint ─ − every 1s + ╮  header, 3 rows
│ ● LIVE  http://…        accepted 12,580 │
╰─────────────────────────────────────────╯
╭ requests/s ─────────────────────────────╮  40 % of the height
│ figures, then the graph                 │
╰─────────────────────────────────────────╯
╭ connections ───────╮╭ new connections/s ╮  the rest
│ figures, graph,    ││ figures, graph,   │
│ R / W / W bars     ││ dropped           │
╰────────────────────╯╰───────────────────╯
 q quit   space pause   m settings   ←→ interval     1 row
```

Wide puts requests on the left and the other two panels stacked on the right.
Tall stacks the three panels. Header and footer keep their place.

## Sections

Each of the three panels can be hidden. The visible ones share the whole space
between the header and the footer, in the same order:

| Visible | Wide | Square and tall |
|---|---|---|
| three | as above | as above |
| two | two columns of the same width | two rows of the same height |
| one | all the space | all the space |

Compact leaves out the rows of the hidden sections.

When the log counts requests at their end, the section of those in progress is
hidden as well. If no other is visible, requests/s is shown.

## Content

- **Header border**: the source, as `nginx-monitor · file`, or only `file` where
  it does not fit beside the interval; and `− every 1s +`, with the value bold
  and bright and the signs in the soft red of the gradient. Without room,
  ` − 1s + `, then nothing.
- **Header**: state (`● CONNECTING`, `● LIVE`, `● PAUSED`, `● DOWN`), what is
  being read and, on the right under the interval, the accepted connections.
  What is being read is the URL without its query or the path of the log; it
  is cut to leave room for the rest.
- **Accepted**: `accepted 12,580`, counted by nginx since it started. With the
  `file` source, `accepted 342 this session`.
- **Problems**: while there is one, a red border, and the problem and the age
  of the last valid reading in the place of the accepted connections.
- **requests/s**: current, average and maximum of the session.
- **connections**: active now, average and maximum; bars for reading, writing
  and waiting. With the `file` source it is **in progress**, without bars, and
  on its bottom border `12,580 finished`, those of the session.
- **new connections/s**: current, average and maximum; with the `endpoint`
  source, dropped per second and dropped in total.
- When the log counts requests at their end, the bottom border of each panel
  says `counted at the end`; compact says it in its last row.

A value that is not known yet is `–`, never `0`. Rates below 100 always have one
decimal.

## Settings menu

`m` opens a window centered over the monitor, which stays alive behind. While it
is open the footer shows `q quit   m close   ←→ interval`.

```text
╭ settings ──────────────────────╮
│ sections                       │
│ › ● requests/s                 │
│   ● connections                │
│   ○ new connections/s          │
│                                │
│ source                         │
│   endpoint                     │
│                                │
│ ↑↓ move  space change  m close │
╰────────────────────────────────╯
```

Four rows can be selected: the three sections and the source, which alternates
between `endpoint` and `file`. The last visible section cannot be hidden. If
the last change could not be saved, `settings not saved` appears on its bottom
border. Where its 34×11 do not fit, only the four rows are left, in 26×6, with
the last one as `source endpoint`.

## Keys

| Key | Action |
|---|---|
| `q`, `Ctrl+C` | quit |
| `Esc` | close the menu, or quit if it is closed |
| `space` | pause and resume; in the menu, change |
| `Enter` | in the menu, change |
| `m` | open and close the menu |
| `↑` `↓` | in the menu, move |
| `←` `→`, `-` `+` | shorten and lengthen the interval |

The interval goes through 0.1, 0.2, 0.5, 1, 2, 5, 10, 30, 60, 120, 300, 600,
1800 and 3600 seconds; from any other value, to the nearest one on that side.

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
