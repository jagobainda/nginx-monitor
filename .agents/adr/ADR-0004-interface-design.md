# ADR-0004: Interface design

## Status

Accepted

## Context

The monitor is used over SSH on half a screen, in a square window, and should
look like btop. The server may have very little traffic.

## Decision

- The layout depends on the size in cells and on the proportion, with the
  square one as the main design. See [ui.md](../ui.md).
- Graphs are braille characters written straight into the ratatui buffer, with
  a color per row.
- The scale is the visible maximum but never less than 10, so a single request
  stays low and green. No percentage is shown, as there is no known maximum.
- `--color auto` uses truecolor when `COLORTERM` says so or in Windows Terminal,
  and 256 colors otherwise, as SSH seldom forwards `COLORTERM`.
- `NO_COLOR` applies to `auto`; an explicit `--color` prevails.
- Of the totals of nginx only the accepted connections are shown, in the
  header, so the graphs get the space. With `file`, the finished requests are
  on the border of their panel.
- The source is in the title of the header, which fits at every size, so the
  panels do not repeat it.
- Settings are a window over the monitor, so their effect is seen at once.

## Alternatives

- **ratatui `Sparkline`**: one style per bar, so no vertical gradient.
- **ratatui `Canvas`**: maps every dot from floating point coordinates and
  colors by shape rather than by row.
- **A fixed scale**: useless without a known maximum.

## Consequences

Over SSH the colors are the 256 ones unless `--color truecolor` is given.
