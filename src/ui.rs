use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Wrap},
};

use crate::{
    args::{Config, Section, Source, format_source},
    graph,
    metrics::{Metrics, Series},
    palette::Palette,
};

use Constraint::{Fill, Length};
use Section::{Connections, NewConnections, Requests};

const NARROW: u16 = 66;

pub struct View<'a> {
    pub config: &'a Config,
    pub metrics: &'a Metrics,
    pub paused: bool,
    pub in_menu: bool,
    pub now: Instant,
    pub palette: &'a Palette,
}

type Format = fn(Option<f64>) -> String;
type Panel = fn(&mut Frame, Rect, &View);

const PANELS: [(Section, Panel); 3] = [
    (Requests, requests),
    (Connections, connections),
    (NewConnections, new_connections),
];

pub fn draw(frame: &mut Frame, view: &View) {
    let area = frame.area();
    let (width, height) = (area.width, area.height);
    if is_too_small(area) {
        let notice = Paragraph::new("Terminal too small").wrap(Wrap { trim: true });
        return frame.render_widget(notice, area);
    }
    if width < 50 || height < 24 {
        return compact(frame, view);
    }

    let [top, middle, footer] = Layout::vertical([Length(3), Fill(1), Length(1)]).areas(area);
    header(frame, top, view);
    let footer = footer.inner(Margin::new(1, 0));
    frame.render_widget(keys(view, footer.width), footer);

    let visible = PANELS.iter().filter(|(section, _)| shows(view, *section));
    let areas = panel_areas(area, middle, visible.clone().count());
    for ((_, panel), area) in visible.zip(areas) {
        panel(frame, area, view);
    }
}

pub(crate) fn is_too_small(window: Rect) -> bool {
    window.width < 26 || window.height < 6
}

pub(crate) fn identity(
    section: Section,
    source: Source,
    palette: &Palette,
) -> (&'static str, Color) {
    match (section, source) {
        (Requests, _) => ("requests/s", palette.requests),
        (Connections, Source::Endpoint) => ("connections", palette.connections),
        (Connections, Source::File) => ("in progress", palette.connections),
        (NewConnections, _) => ("new connections/s", palette.new_connections),
    }
}

fn shows(view: &View, section: Section) -> bool {
    let sections = view.config.sections;
    let counted_at_the_end = view.metrics.counted_at_the_end;
    match section {
        Requests if counted_at_the_end => {
            sections.shows(Requests) || !sections.shows(NewConnections)
        }
        Connections if counted_at_the_end => false,
        _ => sections.shows(section),
    }
}

fn panel_areas(window: Rect, middle: Rect, count: usize) -> Vec<Rect> {
    let ratio = f32::from(window.width) / f32::from(window.height);
    let upper = Length(window.height * 2 / 5);
    let (direction, main, rest_direction) = if ratio >= 2.6 {
        (Direction::Horizontal, Fill(1), Direction::Vertical)
    } else if ratio < 1.4 {
        (Direction::Vertical, upper, Direction::Vertical)
    } else {
        (Direction::Vertical, upper, Direction::Horizontal)
    };
    if count < PANELS.len() {
        let shares = vec![Fill(1); count];
        return Layout::new(direction, shares).split(middle).to_vec();
    }
    let [main, rest] = Layout::new(direction, [main, Fill(1)]).areas(middle);
    let [second, third] = Layout::new(rest_direction, [Fill(1), Fill(1)]).areas(rest);
    vec![main, second, third]
}

fn compact(frame: &mut Frame, view: &View) {
    let (palette, metrics) = (view.palette, view.metrics);
    let area = frame.area();
    let block = main_panel(view, area.width);
    let block = block.title_bottom(keys(view, area.width - 2).centered());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state = state(view);
    let room = inner.width.saturating_sub(state.width() as u16 + 2);
    let mut lines = vec![Line::from(state)];
    match problems(view, inner.width) {
        Some(problems) => lines.push(fitting(problems, inner.width)),
        None => frame.render_widget(fitting(accepted(view), room).right_aligned(), inner),
    }
    let labeled = |name, value, color| {
        let label = label(format!("{name:<11}"), palette);
        Line::from(vec![label, bold(format!("{value:<6}"), color)])
    };
    let is_endpoint = view.config.source == Source::Endpoint;
    let active = if is_endpoint { "active" } else { "progress" };
    let text = palette.text;
    let mut rows: Vec<(_, _, _, Format, _)> = vec![
        (Requests, "requests/s", &metrics.requests, rate, text),
        (Connections, active, &metrics.active, short, text),
        (
            NewConnections,
            "new conn/s",
            &metrics.connections,
            rate,
            text,
        ),
    ];
    if is_endpoint {
        let dropped = &metrics.dropped;
        let color = alarm(dropped.current(), palette);
        rows.push((NewConnections, "dropped/s", dropped, rate, color));
    }
    let rows = rows
        .into_iter()
        .filter(|(section, ..)| shows(view, *section));
    for (_, name, series, format, color) in rows {
        let mut line = labeled(name, format(series.current()), color);
        let room = inner.width.saturating_sub(line.width() as u16);
        line.extend(fitting(statistics(series, format, palette), room));
        lines.push(line);
    }
    if metrics.counted_at_the_end {
        lines.push(Line::from(label("counted at the end", palette)));
    } else if shows(view, Connections) {
        let details = match view.config.source {
            Source::Endpoint => states(view).to_vec(),
            Source::File => vec![("finished", metrics.finished.map(|total| total as f64))],
        };
        for (name, value) in details {
            lines.push(labeled(name, short(value), text));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn header(frame: &mut Frame, area: Rect, view: &View) {
    let palette = view.palette;
    let block = main_panel(view, area.width);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state = state(view);
    let room = inner.width.saturating_sub(state.width() as u16 + 2);
    let notes = problems(view, area.width).unwrap_or_else(|| accepted(view));
    let note = fitting(notes, room);
    let room = usize::from(room).saturating_sub(note.width() + 2);
    let shown = match view.config.source {
        Source::Endpoint => view.config.url.split(['?', '#']).next().unwrap_or_default(),
        Source::File => &view.config.log,
    };
    let shown = match shown.chars().count() {
        length if length <= room => shown.to_string(),
        _ if room < 8 => String::new(),
        _ => shown.chars().take(room - 1).chain(['…']).collect(),
    };
    let left = Line::from(vec![state, Span::raw("  "), label(shown, palette)]);
    frame.render_widget(left, inner);
    frame.render_widget(note.right_aligned(), inner);
}

fn state(view: &View) -> Span<'static> {
    let palette = view.palette;
    let (text, color) = if view.paused {
        ("● PAUSED", palette.paused)
    } else if view.metrics.feed.error.is_some() {
        ("● DOWN", palette.error)
    } else if view.metrics.feed.updated_at.is_some() {
        ("● LIVE", palette.live)
    } else {
        ("● CONNECTING", palette.requests)
    };
    bold(text, color)
}

fn accepted(view: &View) -> Vec<Line<'static>> {
    let palette = view.palette;
    let [exact, rounded] = exact_and_short(view.metrics.accepted)
        .map(|figure| Line::from(vec![label("accepted ", palette), strong(figure, palette)]));
    match view.config.source {
        Source::Endpoint => vec![exact, rounded],
        Source::File => {
            let mut session = exact.clone();
            session.push_span(label(" this session", palette));
            vec![session, exact, rounded]
        }
    }
}

fn problems(view: &View, width: u16) -> Option<Vec<Line<'static>>> {
    let feed = &view.metrics.feed;
    let error = feed.error.as_deref()?;
    let detail = match feed.updated_at {
        Some(at) => {
            let reading = if width < NARROW { "" } else { "last reading " };
            let age = age(view.now.saturating_duration_since(at));
            format!(" · {reading}{age} ago")
        }
        None => " · no reading yet".to_string(),
    };
    let problem = Line::from(Span::styled(error.to_string(), view.palette.error));
    let mut detailed = problem.clone();
    detailed.push_span(label(detail, view.palette));
    Some(vec![detailed, problem])
}

fn requests(frame: &mut Frame, area: Rect, view: &View) {
    GraphPanel {
        section: Requests,
        series: &view.metrics.requests,
        format: rate,
        head: if area.height < 10 { 1 } else { 4 },
        foot: 0,
    }
    .draw(frame, area, view);
}

fn connections(frame: &mut Frame, area: Rect, view: &View) {
    let palette = view.palette;
    let (foot, top) = GraphPanel {
        section: Connections,
        series: &view.metrics.active,
        format: short,
        head: 1,
        foot: match view.config.source {
            Source::Endpoint => 3,
            Source::File => 0,
        },
    }
    .draw(frame, area, view);

    for ((name, value), row) in states(view).into_iter().zip(foot.rows()) {
        let [left, middle, right] = Layout::horizontal([Length(8), Fill(1), Length(6)]).areas(row);
        let color = if value > Some(0.0) {
            palette.connections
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
        section: NewConnections,
        series: &metrics.connections,
        format: rate,
        head: 1,
        foot: match view.config.source {
            Source::Endpoint if is_roomy(area) => 3,
            Source::Endpoint => 1,
            Source::File => 0,
        },
    }
    .draw(frame, area, view);
    if view.config.source == Source::File {
        return;
    }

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
    section: Section,
    series: &'a Series,
    format: Format,
    head: u16,
    foot: u16,
}

impl GraphPanel<'_> {
    fn draw(&self, frame: &mut Frame, area: Rect, view: &View) -> (Rect, f64) {
        let palette = view.palette;
        let (title, accent) = identity(self.section, view.config.source, palette);
        let block = panel(title, accent, accent);
        let inner = block.inner(area);
        let visible = usize::from(inner.width) * 2;
        let samples: Vec<_> = self.series.history().rev().take(visible).collect();
        let top = graph::top(&samples);
        let scale = short(Some(top));
        let scales = [format!(" scale {scale} "), format!(" {scale} ")]
            .map(|text| Line::from(label(text, palette)));
        let room = border_room(title, area.width);
        let block = block.title_top(fitting(scales, room).right_aligned());
        let note = note(view, self.section, inner.width);
        frame.render_widget(block.title_bottom(note.right_aligned()), area);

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

fn note(view: &View, section: Section, width: u16) -> Line<'static> {
    let metrics = view.metrics;
    let line = |text| Line::from(label(text, view.palette));
    match (section, metrics.finished) {
        _ if metrics.counted_at_the_end => line(" counted at the end ".to_string()),
        (Connections, Some(_)) => {
            let totals = exact_and_short(metrics.finished);
            fitting(
                totals.map(|total| line(format!(" {total} finished "))),
                width,
            )
        }
        _ => Line::default(),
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

fn keys(view: &View, width: u16) -> Line<'static> {
    let palette = view.palette;
    let pause = if view.paused { "resume" } else { "pause" };
    let hints: &[_] = if view.in_menu {
        &[("q", "quit"), ("m", "close"), ("←→", "interval")]
    } else {
        &[
            ("q", "quit"),
            ("space", pause),
            ("m", "settings"),
            ("←→", "interval"),
        ]
    };
    let all = [" ", ""].map(|gap| hint_line(hints, gap, palette));
    let counts = (1..hints.len()).rev();
    let fewer = counts.map(|count| hint_line(&hints[..count], " ", palette));
    fitting(all.into_iter().chain(fewer), width)
}

pub(crate) fn hint_line(
    hints: &[(&str, &str)],
    gap: &'static str,
    palette: &Palette,
) -> Line<'static> {
    let hints = hints.iter().map(|(key, action)| {
        vec![
            strong(format!(" {key}"), palette),
            label(format!(" {action} "), palette),
        ]
    });
    Line::from(hints.collect::<Vec<_>>().join(&Span::raw(gap)))
}

fn interval(view: &View) -> [Line<'static>; 2] {
    let palette = view.palette;
    let sign = |text| Span::styled(text, palette.gradient(1.0));
    ["every ", ""].map(|every| {
        Line::from(vec![
            sign(" − "),
            label(every, palette),
            strong(format!("{:?}", view.config.interval), palette),
            sign(" + "),
        ])
    })
}

fn main_panel(view: &View, width: u16) -> Block<'static> {
    let palette = view.palette;
    let border = match view.metrics.feed.error {
        Some(_) => palette.error,
        None => palette.border,
    };
    let source = format_source(view.config.source);
    let full = format!("nginx-monitor · {source}");
    let intervals = interval(view);
    let is_full = border_room(&full, width) >= intervals[1].width() as u16;
    let title = if is_full { &full } else { source };
    let interval = fitting(intervals, border_room(title, width));
    panel(title, border, palette.text).title_top(interval.right_aligned())
}

pub(crate) fn panel(title: &str, border: Color, accent: Color) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title_top(Line::styled(
            format!(" {title} "),
            Style::new().fg(accent).bold(),
        ))
        .padding(Padding::horizontal(1))
}

fn border_room(title: &str, width: u16) -> u16 {
    width.saturating_sub(Span::raw(title).width() as u16 + 5)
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

pub(crate) fn label(text: impl Into<Cow<'static, str>>, palette: &Palette) -> Span<'static> {
    Span::styled(text, palette.muted)
}

fn strong(text: String, palette: &Palette) -> Span<'static> {
    bold(text, palette.text)
}

pub(crate) fn bold(text: impl Into<Cow<'static, str>>, color: Color) -> Span<'static> {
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

fn exact_and_short(count: Option<u64>) -> [String; 2] {
    let exact = count.map_or_else(unknown, grouped);
    [exact, short(count.map(|count| count as f64))]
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
