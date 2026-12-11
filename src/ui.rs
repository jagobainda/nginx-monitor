use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Flex, Layout, Margin, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Wrap},
};

use crate::{
    graph,
    metrics::{Metrics, Series},
    palette::Palette,
};

use Constraint::{Fill, Length};

const NARROW: u16 = 66;

pub struct View<'a> {
    pub metrics: &'a Metrics,
    pub url: &'a str,
    pub interval: Duration,
    pub paused: bool,
    pub now: Instant,
    pub palette: &'a Palette,
}

type Format = fn(Option<f64>) -> String;

pub fn draw(frame: &mut Frame, view: &View) {
    let area = frame.area();
    let (width, height) = (area.width, area.height);
    if width < 26 || height < 6 {
        let notice = Paragraph::new("Terminal too small").wrap(Wrap { trim: true });
        return frame.render_widget(notice, area);
    }
    if width < 50 || height < 24 {
        return compact(frame, view);
    }

    let totals_height = if width < NARROW { 4 } else { 3 };
    let [top, middle, bottom, footer] =
        Layout::vertical([Length(3), Fill(1), Length(totals_height), Length(1)]).areas(area);
    header(frame, top, view);
    totals(frame, bottom, view);
    frame.render_widget(keys(view), footer.inner(Margin::new(1, 0)));

    let ratio = f32::from(width) / f32::from(height);
    let halves = [Fill(1), Fill(1)];
    let (main, rest, direction) = if ratio >= 2.6 {
        let [left, right] = Layout::horizontal(halves).areas(middle);
        (left, right, Direction::Vertical)
    } else {
        let [upper, lower] = Layout::vertical([Length(height * 2 / 5), Fill(1)]).areas(middle);
        let direction = if ratio < 1.4 {
            Direction::Vertical
        } else {
            Direction::Horizontal
        };
        (upper, lower, direction)
    };
    let [second, third] = Layout::new(direction, halves).areas(rest);
    requests(frame, main, view);
    connections(frame, second, view);
    new_connections(frame, third, view);
}

fn compact(frame: &mut Frame, view: &View) {
    let (palette, metrics) = (view.palette, view.metrics);
    let block = main_panel(view).title_bottom(keys(view).centered());
    let inner = block.inner(frame.area());
    frame.render_widget(block, frame.area());

    let mut lines = vec![Line::from(state(view))];
    if metrics.error.is_some() {
        lines.push(fitting(problems(view, inner.width), inner.width));
    }
    let labeled = |name, value, color| {
        let label = label(format!("{name:<11}"), palette);
        Line::from(vec![label, bold(format!("{value:<6}"), color)])
    };
    let dropped = alarm(metrics.dropped.current(), palette);
    let rows: [(_, _, Format, _); 4] = [
        ("requests/s", &metrics.requests, rate, palette.text),
        ("active", &metrics.active, short, palette.text),
        ("new conn/s", &metrics.connections, rate, palette.text),
        ("dropped/s", &metrics.dropped, rate, dropped),
    ];
    for (name, series, format, color) in rows {
        let mut line = labeled(name, format(series.current()), color);
        let room = inner.width.saturating_sub(line.width() as u16);
        line.extend(fitting(statistics(series, format, palette), room));
        lines.push(line);
    }
    let requests = metrics.status.map(|status| status.requests as f64);
    for (name, value) in [("requests", requests)].into_iter().chain(states(view)) {
        lines.push(labeled(name, short(value), palette.text));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn header(frame: &mut Frame, area: Rect, view: &View) {
    let palette = view.palette;
    let interval = Line::styled(format!(" every {:?} ", view.interval), palette.muted);
    let block = main_panel(view).title_top(interval.right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state = state(view);
    let room = inner.width.saturating_sub(state.width() as u16 + 2);
    let problem = fitting(problems(view, area.width), room);
    let room = usize::from(room).saturating_sub(problem.width() + 2);
    let shown = view.url.split(['?', '#']).next().unwrap_or_default();
    let url = match shown.chars().count() {
        length if length <= room => shown.to_string(),
        _ if room < 8 => String::new(),
        _ => shown.chars().take(room - 1).chain(['…']).collect(),
    };
    let left = Line::from(vec![state, Span::raw("  "), label(url, palette)]);
    frame.render_widget(left, inner);
    frame.render_widget(problem.right_aligned(), inner);
}

fn state(view: &View) -> Span<'static> {
    let palette = view.palette;
    let (text, color) = if view.paused {
        ("● PAUSED", palette.paused)
    } else if view.metrics.error.is_some() {
        ("● DOWN", palette.error)
    } else if view.metrics.status.is_some() {
        ("● LIVE", palette.live)
    } else {
        ("● CONNECTING", palette.requests)
    };
    bold(text, color)
}

fn problems(view: &View, width: u16) -> Vec<Line<'static>> {
    let Some(error) = &view.metrics.error else {
        return Vec::new();
    };
    let detail = match view.metrics.updated_at {
        Some(at) => {
            let reading = if width < NARROW { "" } else { "last reading " };
            let age = age(view.now.saturating_duration_since(at));
            format!(" · {reading}{age} ago")
        }
        None => " · no reading yet".to_string(),
    };
    let problem = Span::styled(error.clone(), view.palette.error);
    let detail = label(detail, view.palette);
    vec![
        Line::from(vec![problem.clone(), detail]),
        Line::from(problem),
    ]
}

fn requests(frame: &mut Frame, area: Rect, view: &View) {
    GraphPanel {
        title: "requests/s",
        accent: view.palette.requests,
        series: &view.metrics.requests,
        format: rate,
        head: if area.height < 10 { 1 } else { 4 },
        foot: 0,
    }
    .draw(frame, area, view.palette);
}

fn connections(frame: &mut Frame, area: Rect, view: &View) {
    let (palette, accent) = (view.palette, view.palette.connections);
    let (foot, top) = GraphPanel {
        title: "connections",
        accent,
        series: &view.metrics.active,
        format: short,
        head: 1,
        foot: 3,
    }
    .draw(frame, area, palette);

    for ((name, value), row) in states(view).into_iter().zip(foot.rows()) {
        let [left, middle, right] = Layout::horizontal([Length(8), Fill(1), Length(6)]).areas(row);
        let color = if value > Some(0.0) {
            accent
        } else {
            palette.muted
        };
        let bar = value.map(|value| bar(value, top, middle.width));
        frame.render_widget(label(name, palette), left);
        frame.render_widget(Span::styled(bar.unwrap_or_default(), color), middle);
        let figure = Line::from(strong(short(value), palette));
        frame.render_widget(figure.right_aligned(), right);
    }
}

fn new_connections(frame: &mut Frame, area: Rect, view: &View) {
    let (palette, metrics) = (view.palette, view.metrics);
    let (foot, _) = GraphPanel {
        title: "new connections/s",
        accent: palette.new_connections,
        series: &metrics.connections,
        format: rate,
        head: 1,
        foot: if is_roomy(area) { 3 } else { 1 },
    }
    .draw(frame, area, palette);

    let per_second = metrics.dropped.current();
    let total = metrics.status.map(|status| status.dropped() as f64);
    let per_second = bold(rate(per_second), alarm(per_second, palette));
    let total = bold(short(total), alarm(total, palette));
    if is_roomy(area) {
        let rows = [("dropped/s", per_second), ("dropped total", total)];
        for ((name, figure), row) in rows.into_iter().zip(foot.rows().skip(1)) {
            frame.render_widget(label(name, palette), row);
            frame.render_widget(Line::from(figure).right_aligned(), row);
        }
    } else {
        let per_second = Line::from(vec![label("dropped/s ", palette), per_second]);
        let totals = ["dropped total ", "total "]
            .map(|name| Line::from(vec![label(name, palette), total.clone()]));
        let room = foot.width.saturating_sub(per_second.width() as u16 + 1);
        frame.render_widget(per_second, foot);
        frame.render_widget(fitting(totals, room).right_aligned(), foot);
    }
}

struct GraphPanel<'a> {
    title: &'static str,
    accent: Color,
    series: &'a Series,
    format: Format,
    head: u16,
    foot: u16,
}

impl GraphPanel<'_> {
    fn draw(&self, frame: &mut Frame, area: Rect, palette: &Palette) -> (Rect, f64) {
        let block = panel(self.title, self.accent, self.accent);
        let inner = block.inner(area);
        let visible = usize::from(inner.width) * 2;
        let samples: Vec<_> = self.series.history().rev().take(visible).collect();
        let top = graph::top(&samples);
        let scale = short(Some(top));
        let scales = [format!(" scale {scale} "), format!(" {scale} ")]
            .map(|text| Line::from(label(text, palette)));
        let room = area.width.saturating_sub(self.title.len() as u16 + 5);
        frame.render_widget(block.title_top(fitting(scales, room).right_aligned()), area);

        let gap = u16::from(is_roomy(area));
        let [head, _, body, _, foot] = Layout::vertical([
            Length(self.head),
            Length(gap),
            Fill(1),
            Length(gap * self.foot.min(1)),
            Length(self.foot),
        ])
        .areas(inner);
        figures(frame, head, self.series, self.format, palette);
        graph::draw(&samples, top, palette, body, frame.buffer_mut());
        (foot, top)
    }
}

fn figures(frame: &mut Frame, area: Rect, series: &Series, format: Format, palette: &Palette) {
    let now = format(series.current());
    let [both, maximum] = statistics(series, format, palette);
    let (now, statistics) = if area.height > 1 {
        let average = Line::from(both.spans[..2].to_vec());
        (
            large(&now, palette),
            vec![Line::default(), average, maximum],
        )
    } else {
        let room = area.width.saturating_sub(now.chars().count() as u16 + 1);
        let statistics = vec![fitting([both, maximum], room)];
        (Paragraph::new(strong(now, palette)), statistics)
    };
    frame.render_widget(now, area);
    frame.render_widget(Paragraph::new(statistics).right_aligned(), area);
}

fn states(view: &View) -> [(&'static str, Option<f64>); 3] {
    let status = view.metrics.status;
    [
        ("reading", status.map(|status| status.reading as f64)),
        ("writing", status.map(|status| status.writing as f64)),
        ("waiting", status.map(|status| status.waiting as f64)),
    ]
}

fn totals(frame: &mut Frame, area: Rect, view: &View) {
    let palette = view.palette;
    let block = panel("totals", palette.totals, palette.totals);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let status = view.metrics.status;
    let ratio = status.and_then(|status| status.requests_per_connection());
    let items = |format: fn(u64) -> String| {
        [
            ("accepted ", status.map(|status| format(status.accepts))),
            ("handled ", status.map(|status| format(status.handled))),
            ("requests ", status.map(|status| format(status.requests))),
            ("req/conn ", ratio.map(|ratio| short(Some(ratio)))),
        ]
        .map(|(name, value)| {
            let value = value.unwrap_or_else(unknown);
            Line::from(vec![label(name, palette), strong(value, palette)])
        })
    };
    let per_row = if inner.height < 2 { 4 } else { 2 };
    let fits = |row: &[Line]| {
        let width: usize = row.iter().map(|item| item.width() + 2).sum();
        width <= usize::from(inner.width) + 2
    };
    let mut shown = items(grouped);
    if !shown.chunks(per_row).all(fits) {
        shown = items(|value| short(Some(value as f64)));
    }
    for (items, row) in shown.chunks(per_row).zip(inner.rows()) {
        let widths = items.iter().map(|item| Length(item.width() as u16));
        let cells = Layout::horizontal(widths)
            .flex(Flex::SpaceBetween)
            .split(row);
        for (item, cell) in items.iter().zip(cells.iter()) {
            frame.render_widget(item, *cell);
        }
    }
}

fn keys(view: &View) -> Line<'static> {
    let palette = view.palette;
    let pause = if view.paused { " resume " } else { " pause " };
    Line::from(vec![
        strong(" q".to_string(), palette),
        label(" quit   ", palette),
        strong("space".to_string(), palette),
        label(pause, palette),
    ])
}

fn main_panel(view: &View) -> Block<'static> {
    let palette = view.palette;
    let border = match view.metrics.error {
        Some(_) => palette.error,
        None => palette.border,
    };
    panel("nginx-monitor", border, palette.text)
}

fn panel(title: &str, border: Color, accent: Color) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title_top(Line::styled(
            format!(" {title} "),
            Style::new().fg(accent).bold(),
        ))
        .padding(Padding::horizontal(1))
}

fn statistics(series: &Series, format: Format, palette: &Palette) -> [Line<'static>; 2] {
    let [average, maximum] = [series.average(), series.maximum()]
        .map(|value| strong(format!("{:>4}", format(value)), palette));
    let both = vec![
        label("avg ", palette),
        average,
        label("  max ", palette),
        maximum.clone(),
    ];
    [both, vec![label("max ", palette), maximum]].map(Line::from)
}

fn fitting<'a>(candidates: impl IntoIterator<Item = Line<'a>>, width: u16) -> Line<'a> {
    candidates
        .into_iter()
        .find(|line| line.width() <= usize::from(width))
        .unwrap_or_default()
}

fn label(text: impl Into<Cow<'static, str>>, palette: &Palette) -> Span<'static> {
    Span::styled(text, palette.muted)
}

fn strong(text: String, palette: &Palette) -> Span<'static> {
    bold(text, palette.text)
}

fn bold(text: impl Into<Cow<'static, str>>, color: Color) -> Span<'static> {
    Span::styled(text, Style::new().fg(color).bold())
}

fn alarm(dropped: Option<f64>, palette: &Palette) -> Color {
    if dropped > Some(0.0) {
        palette.error
    } else {
        palette.muted
    }
}

fn is_roomy(area: Rect) -> bool {
    area.height >= 12
}

fn large(figure: &str, palette: &Palette) -> Paragraph<'static> {
    let (digits, unit) = figure.split_at(figure.trim_end_matches(char::is_alphabetic).len());
    let rows = [0, 1, 2].map(|row| {
        let digits: Vec<&str> = digits.chars().map(|digit| glyph(digit)[row]).collect();
        let unit = if row == 2 { unit } else { "" };
        Line::from(strong(format!("{} {unit}", digits.join(" ")), palette))
    });
    Paragraph::new([vec![Line::default()], rows.to_vec()].concat())
}

fn glyph(character: char) -> [&'static str; 3] {
    match character {
        '0' => ["█▀█", "█ █", "▀▀▀"],
        '1' => ["▀█ ", " █ ", "▀▀▀"],
        '2' => ["▀▀█", "█▀▀", "▀▀▀"],
        '3' => ["▀▀█", " ▀█", "▀▀▀"],
        '4' => ["█ █", "▀▀█", "  ▀"],
        '5' => ["█▀▀", "▀▀█", "▀▀▀"],
        '6' => ["█▀▀", "█▀█", "▀▀▀"],
        '7' => ["▀▀█", "  █", "  ▀"],
        '8' => ["█▀█", "█▀█", "▀▀▀"],
        '9' => ["█▀█", "▀▀█", "▀▀▀"],
        '–' => ["   ", "▀▀▀", "   "],
        ',' => ["  ", "  ", "▄▀"],
        _ => [" ", " ", "▀"],
    }
}

fn bar(value: f64, top: f64, width: u16) -> String {
    if value == 0.0 {
        return "⠄".to_string();
    }
    let halves = (value / top).min(1.0) * f64::from(width) * 2.0;
    let halves = halves.round().max(1.0) as usize;
    "⠿".repeat(halves / 2) + ["", "⠇"][halves % 2]
}

fn unknown() -> String {
    "–".to_string()
}

fn rate(value: Option<f64>) -> String {
    match value {
        Some(value) if value < 99.95 => format!("{value:.1}"),
        _ => short(value),
    }
}

fn short(value: Option<f64>) -> String {
    let Some(value) = value else {
        return unknown();
    };
    if value < 99.95 && value.fract() != 0.0 {
        return format!("{value:.1}");
    }
    if value < 9999.5 {
        return grouped(value.round() as u64);
    }
    let (mut scaled, mut units) = (value, "kMGTPE".chars());
    let mut unit = ' ';
    while scaled >= 999.5 {
        scaled /= 1000.0;
        unit = units.next().unwrap_or(unit);
    }
    let decimals = usize::from(scaled < 99.95);
    format!("{scaled:.decimals$}{unit}")
}

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn age(elapsed: Duration) -> String {
    match elapsed.as_secs() {
        seconds @ 0..60 => format!("{seconds}s"),
        seconds @ 60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        seconds => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}
