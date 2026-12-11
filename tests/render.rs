use std::{
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    args::{
        Config,
        Section::{self, Connections, NewConnections, Requests},
        Sections, Source,
    },
    log::Traffic,
    menu::Menu,
    metrics::{Metrics, Reading},
    palette::{ColorMode, Palette},
    status::Status,
    ui::{self, View},
};
use ratatui::{
    Frame, Terminal,
    backend::TestBackend,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
};

const FULL_SIZES: [(u16, u16); 7] = [
    (100, 50),
    (80, 40),
    (60, 30),
    (160, 45),
    (80, 24),
    (50, 60),
    (50, 24),
];
const SMALL_SIZES: [(u16, u16); 3] = [(30, 8), (26, 6), (49, 60)];

const MENU_SIZES: [(u16, u16); 7] = [
    (100, 50),
    (80, 40),
    (60, 30),
    (160, 45),
    (80, 24),
    (50, 60),
    (34, 11),
];
const SMALL_MENU_SIZES: [(u16, u16); 4] = [(30, 8), (26, 6), (33, 60), (80, 10)];

const COMBINATIONS: [&[Section]; 7] = [
    &[Requests, Connections, NewConnections],
    &[Requests, Connections],
    &[Requests, NewConnections],
    &[Connections, NewConnections],
    &[Requests],
    &[Connections],
    &[NewConnections],
];

const QUIET: Status = Status {
    active: 1,
    accepts: 1,
    handled: 1,
    requests: 1,
    reading: 0,
    writing: 1,
    waiting: 0,
};

struct Scene {
    metrics: Metrics,
    now: Instant,
    paused: bool,
    config: Config,
}

impl Scene {
    fn connecting() -> Self {
        Self::with(Source::Endpoint)
    }

    fn file() -> Self {
        Self::with(Source::File)
    }

    fn with(source: Source) -> Self {
        Self {
            metrics: Metrics::new(source),
            now: Instant::now(),
            paused: false,
            config: Config {
                source,
                ..Config::default()
            },
        }
    }

    fn live(requests_per_second: u64, dropped_per_second: u64) -> Self {
        Self::connecting().running(requests_per_second, dropped_per_second)
    }

    fn running(mut self, requests_per_second: u64, dropped_per_second: u64) -> Self {
        for second in 0..400 {
            let status = Status {
                active: requests_per_second + 1,
                accepts: 1000 + second * (requests_per_second + dropped_per_second + 1),
                handled: 1000 + second * (requests_per_second + 1),
                requests: 1000 + second * (requests_per_second + 1),
                reading: 0,
                writing: 1,
                waiting: requests_per_second,
            };
            self = self.read(1, Ok(status), Ok(each(requests_per_second)));
        }
        self
    }

    fn peak() -> Self {
        Self::connecting().at_peak()
    }

    fn at_peak(self) -> Self {
        self.running(309_000_000, 1_000_000)
    }

    fn at_maximum(mut self) -> Self {
        for count in [0, u64::MAX] {
            let status = Status {
                active: count,
                accepts: count,
                handled: count / 2,
                requests: count,
                reading: count,
                writing: count,
                waiting: count,
            };
            self = self.read(1, Ok(status), Ok(each(count)));
        }
        self
    }

    fn down(self, error: &str) -> Self {
        self.read(12, Err(error), Ok(each(0)))
    }

    fn log_down(self, error: &'static str) -> Self {
        self.read(12, Ok(QUIET), Err(error))
    }

    fn paused(mut self) -> Self {
        self.paused = true;
        self
    }

    fn showing(mut self, visible: &[Section]) -> Self {
        self.config.sections = Sections::default();
        for section in [Requests, Connections, NewConnections] {
            if !visible.contains(&section) {
                self.config.sections.toggle(section);
            }
        }
        self
    }

    fn read(
        mut self,
        seconds: u64,
        status: Result<Status, &str>,
        traffic: Result<Traffic, &'static str>,
    ) -> Self {
        self.now += Duration::from_secs(seconds);
        let reading = Reading {
            status: status.map_err(str::to_string),
            traffic: (self.config.source == Source::File).then_some(traffic),
        };
        self.metrics.record(self.now, reading);
        self
    }

    fn draw(&self, size: (u16, u16)) -> Buffer {
        self.draw_under(size, &palette(), false, |_| {})
    }

    fn draw_menu(&self, size: (u16, u16), menu: &Menu, palette: &Palette) -> Buffer {
        self.draw_under(size, palette, true, |frame| {
            menu.draw(frame, &self.config, palette, true);
        })
    }

    fn draw_under(
        &self,
        (width, height): (u16, u16),
        palette: &Palette,
        in_menu: bool,
        above: impl Fn(&mut Frame),
    ) -> Buffer {
        let view = View {
            config: &self.config,
            metrics: &self.metrics,
            paused: self.paused,
            in_menu,
            now: self.now,
            palette,
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let draw = |frame: &mut Frame| {
            ui::draw(frame, &view);
            above(frame);
        };
        terminal.draw(draw).unwrap();
        terminal.backend().buffer().clone()
    }

    fn text(&self, size: (u16, u16)) -> String {
        rows(&self.draw(size)).join("\n")
    }
}

fn each(count: u64) -> Traffic {
    Traffic {
        requests: count,
        connections: count,
    }
}

fn palette() -> Palette {
    Palette::new(ColorMode::TrueColor)
}

fn scenes() -> Vec<(&'static str, Scene)> {
    vec![
        ("connecting", Scene::connecting()),
        ("zero", Scene::live(0, 0)),
        ("low", Scene::live(1, 0)),
        ("peak", Scene::peak()),
        ("maximum", Scene::connecting().at_maximum()),
        ("peak down", Scene::peak().down("not a stub_status page")),
        ("down", Scene::connecting().down("connection refused")),
        ("paused", Scene::live(50, 0).paused()),
        ("file connecting", Scene::file()),
        ("file", Scene::file().running(50, 3)),
        ("file peak", Scene::file().at_peak()),
        ("file maximum", Scene::file().at_maximum()),
        (
            "file without log",
            Scene::file().log_down("log has another format"),
        ),
        (
            "file that failed",
            Scene::file()
                .at_peak()
                .log_down("log permission denied")
                .paused(),
        ),
        (
            "file without endpoint",
            Scene::file().at_peak().down("not a stub_status page"),
        ),
        (
            "file without both",
            Scene::file().read(
                1,
                Err("not a stub_status page"),
                Err("log has another format"),
            ),
        ),
    ]
}

fn sizes() -> impl Iterator<Item = (u16, u16)> {
    FULL_SIZES.into_iter().chain(SMALL_SIZES)
}

fn rows(buffer: &Buffer) -> Vec<String> {
    buffer
        .content
        .chunks(usize::from(buffer.area.width))
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn boxes(buffer: &Buffer, context: &str) -> Vec<Rect> {
    let symbol = |x, y| buffer[(x, y)].symbol();
    let corners = buffer.area.positions();
    let corners = corners.filter(|corner| symbol(corner.x, corner.y) == "╭");
    let closed = corners.map(|corner| {
        let (left, top) = (corner.x, corner.y);
        let context = format!("{context} box at {left},{top}");
        let right = (left..buffer.area.width).find(|x| symbol(*x, top) == "╮");
        let bottom = (top..buffer.area.height).find(|y| symbol(left, *y) == "╰");
        let right = right.unwrap_or_else(|| panic!("{context}: no ╮"));
        let bottom = bottom.unwrap_or_else(|| panic!("{context}: no ╰"));
        assert_eq!(symbol(right, bottom), "╯", "{context}");
        for y in top + 1..bottom {
            assert_eq!(symbol(left, y), "│", "{context} row {y}");
            assert_eq!(symbol(right, y), "│", "{context} row {y}");
        }
        Rect::new(left, top, right - left + 1, bottom - top + 1)
    });
    closed.collect()
}

fn menu_at(item: usize) -> Menu {
    let mut menu = Menu::default();
    for _ in 0..item {
        menu.down();
    }
    menu
}

fn menu_area(buffer: &Buffer) -> Option<Rect> {
    let rows = rows(buffer);
    let (top, left) = rows.iter().enumerate().find_map(|(y, row)| {
        let (before, _) = row.split_once("╭ settings ")?;
        Some((y, before.chars().count()))
    })?;
    let right = left
        + rows[top]
            .chars()
            .skip(left)
            .position(|symbol| symbol == '╮')?;
    let mut column = rows[top..].iter().map(|row| row.chars().nth(left));
    let bottom = top + column.position(|symbol| symbol == Some('╰'))?;
    let [left, top, right, bottom] = [left, top, right, bottom].map(|value| value as u16);
    Some(Rect::new(left, top, right - left + 1, bottom - top + 1))
}

fn menu_lines(buffer: &Buffer) -> Vec<String> {
    let area =
        menu_area(buffer).unwrap_or_else(|| panic!("no menu in\n{}", rows(buffer).join("\n")));
    let lines = rows(buffer).into_iter().skip(usize::from(area.y) + 1);
    let lines = lines.take(usize::from(area.height) - 2).map(|row| {
        let line = row.chars().skip(usize::from(area.x));
        let line: String = line.take(usize::from(area.width)).collect();
        let line = line
            .strip_prefix('│')
            .and_then(|line| line.strip_suffix('│'));
        line.unwrap().trim_end().to_string()
    });
    lines.collect()
}

fn menu_rows(visible: &[Section], selected: usize, source: &str) -> [String; 4] {
    let names = [Requests, Connections, NewConnections].map(|section| {
        let dot = if visible.contains(&section) {
            "●"
        } else {
            "○"
        };
        format!("{dot} {}", title(section))
    });
    let [requests, connections, new_connections] = names;
    let mut item = 0;
    [requests, connections, new_connections, source.to_string()].map(|row| {
        let marker = if item == selected { "›" } else { " " };
        item += 1;
        format!(" {marker} {row}")
    })
}

fn title(section: Section) -> &'static str {
    match section {
        Requests => "requests/s",
        Connections => "connections",
        NewConnections => "new connections/s",
    }
}

fn assert_contains(text: &str, expected: &[&str], context: &str) {
    for word in expected {
        assert!(text.contains(word), "{context}: no {word:?} in\n{text}");
    }
}

fn has_color(buffer: &Buffer, color: Color) -> bool {
    buffer.content.iter().any(|cell| cell.fg == color)
}

#[test]
fn full_layouts_show_everything() {
    for (name, scene) in scenes() {
        for size in FULL_SIZES {
            assert_contains(
                &scene.text(size),
                &[
                    " nginx-monitor ",
                    " − every 1s + ",
                    " requests/s ",
                    " connections ",
                    " new connections/s ",
                    "reading ",
                    "writing ",
                    "waiting ",
                    "dropped/s ",
                    "q quit",
                    "space ",
                    "m settings",
                    "←→ interval",
                ],
                &format!("{name} {size:?}"),
            );
        }
    }
}

#[test]
fn compact_layouts_show_the_figures() {
    for (name, scene) in scenes() {
        for size in SMALL_SIZES {
            assert_contains(
                &scene.text(size),
                &["● ", "requests/s ", "active ", "q quit", "space "],
                &format!("{name} {size:?}"),
            );
        }
    }
}

#[test]
fn the_interval_is_shortened_where_it_does_not_fit() {
    let mut scene = Scene::live(50, 0);

    for (size, expected) in [((49, 60), "─ − every 1s + ╮"), ((26, 6), "─ − 1s + ╮")] {
        assert_contains(&scene.text(size), &[expected], expected);
    }

    scene.config.interval = Duration::from_millis(100);
    assert_contains(&scene.text((30, 8)), &["─ − 100ms + ╮"], "30x8");
    assert!(!scene.text((26, 6)).contains("100ms"));
}

#[test]
fn the_interval_stands_out() {
    let palette = palette();
    let buffer = Scene::live(50, 0).draw((100, 50));
    let color = |symbol| {
        let mut border = buffer.content[..100].iter();
        border.find(|cell| cell.symbol() == symbol).unwrap().fg
    };

    assert_eq!(color("−"), palette.gradient(1.0));
    assert_eq!(color("1"), palette.text);
    assert_eq!(color("+"), palette.gradient(1.0));
}

#[test]
fn closed_boxes_fill_the_window_with_the_visible_sections_in_order() {
    for (name, mut scene) in scenes() {
        for visible in COMBINATIONS {
            scene = scene.showing(visible);
            for size in sizes() {
                let context = format!("{name} {size:?} {visible:?}");
                let buffer = scene.draw(size);
                let is_full = FULL_SIZES.contains(&size);
                let mut titles = vec!["nginx-monitor"];
                if is_full {
                    titles.extend(visible.iter().map(|section| title(*section)));
                }

                let boxes = boxes(&buffer, &context);
                let rows = rows(&buffer);

                assert_eq!(boxes.len(), titles.len(), "{context}");
                for (area, title) in boxes.iter().zip(titles) {
                    let top = rows[usize::from(area.y)].chars();
                    let top: String = top.skip(usize::from(area.x)).collect();
                    assert!(top.starts_with(&format!("╭ {title} ")), "{context}: {top}");
                }
                for position in buffer.area.positions() {
                    let around = boxes.iter().filter(|area| area.contains(position));
                    let is_footer = is_full && position.y == size.1 - 1;
                    let expected = usize::from(!is_footer);
                    assert_eq!(around.count(), expected, "{context} {position}");
                }
            }
        }
    }
}

#[test]
fn two_sections_share_the_space_equally() {
    for visible in &COMBINATIONS[1..4] {
        let scene = Scene::peak().showing(visible);
        for size in FULL_SIZES {
            let context = format!("{size:?} {visible:?}");
            let areas = boxes(&scene.draw(size), &context);
            let [_, first, second] = areas[..] else {
                panic!("{context}: {areas:?}");
            };

            if [(160, 45), (80, 24)].contains(&size) {
                assert_eq!(first.y, second.y, "{context}");
                assert_eq!(first.width, second.width, "{context}");
            } else {
                assert_eq!(first.x, second.x, "{context}");
                assert!(first.height.abs_diff(second.height) <= 1, "{context}");
            }
        }
    }
}

#[test]
fn compact_layouts_leave_out_the_rows_of_the_hidden_sections() {
    for (name, mut scene) in scenes() {
        for visible in COMBINATIONS {
            scene = scene.showing(visible);
            let shown: Vec<_> = rows(&scene.draw((49, 60)))
                .iter()
                .filter_map(|row| row.trim_start_matches("│ ").split_once(' '))
                .map(|(label, _)| label.to_string())
                .collect();

            for (label, section) in [
                ("requests/s", Requests),
                ("active", Connections),
                ("new", NewConnections),
                ("dropped/s", NewConnections),
                ("reading", Connections),
                ("writing", Connections),
                ("waiting", Connections),
            ] {
                assert_eq!(
                    shown.iter().any(|shown| shown == label),
                    visible.contains(&section),
                    "{name} {visible:?}: {label} in {shown:?}"
                );
            }
        }
    }
}

#[test]
fn figures_are_unknown_before_the_first_reading() {
    for size in FULL_SIZES {
        assert_contains(
            &Scene::connecting().text(size),
            &["● CONNECTING", "max    –", "dropped/s ", "accepted –"],
            &format!("{size:?}"),
        );
    }
}

#[test]
fn large_figures_fit() {
    let scene = Scene::peak();

    assert_contains(
        &scene.text((100, 50)),
        &["max 309M", "scale 309M", "399M"],
        "wide figures",
    );
    for size in FULL_SIZES {
        let context = format!("{size:?}");
        let text = scene.text(size);
        assert_contains(&text, &["309M", "1.0M", "123,690,001,399"], &context);
    }
}

#[test]
fn accepted_ends_the_first_line_unless_there_is_a_problem() {
    for (name, scene) in scenes() {
        for size in FULL_SIZES.into_iter().chain([(49, 60)]) {
            let row = rows(&scene.draw(size)).swap_remove(1);
            let context = format!("{name} {size:?}: {row}");
            let problem = scene.metrics.problem();
            let Some((_, accepted)) = row.split_once(" accepted ") else {
                assert!(problem.is_some(), "{context}");
                continue;
            };
            assert!(problem.is_none(), "{context}");
            let figure = accepted.trim_end_matches(" │");
            let figure = figure.trim_end_matches(" this session");
            assert!(!figure.is_empty() && !figure.contains(' '), "{context}");
        }
    }
}

#[test]
fn accepted_is_shortened_where_it_does_not_fit() {
    let scene = Scene::peak();

    assert_contains(&scene.text((30, 8)), &["● LIVE", "accepted 124G │"], "30x8");
    assert!(!scene.paused().text((26, 6)).contains("accepted"));
}

#[test]
fn there_are_no_totals() {
    for (name, scene) in scenes() {
        for size in sizes() {
            let text = scene.text(size);

            for word in ["totals", "handled", "req/conn", "requests "] {
                assert!(!text.contains(word), "{name} {size:?}: {word:?} in\n{text}");
            }
        }
    }
}

#[test]
fn down_shows_the_problem_and_the_last_reading() {
    let scene = Scene::live(50, 0).down("connection refused");

    for size in [(100, 50), (80, 40), (80, 24), (160, 45)] {
        assert_contains(
            &scene.text(size),
            &[
                "● DOWN",
                "http://127",
                "connection refused · last reading 12s ago",
                "max   50",
            ],
            &format!("{size:?}"),
        );
    }
    for size in [(60, 30), (50, 60), (50, 24)] {
        assert_contains(
            &scene.text(size),
            &["● DOWN  http", "connection refused · 12s ago", "max   50"],
            &format!("{size:?}"),
        );
    }
    for size in SMALL_SIZES {
        assert_contains(
            &scene.text(size),
            &["● DOWN", "connection refused"],
            &format!("{size:?}"),
        );
    }
}

#[test]
fn down_from_the_start_says_there_is_no_reading() {
    let scene = Scene::connecting().down("connection refused");

    for size in FULL_SIZES {
        assert_contains(
            &scene.text(size),
            &["● DOWN", "connection refused · no reading yet"],
            &format!("{size:?}"),
        );
    }
}

#[test]
fn paused_shows_how_to_resume() {
    let scene = Scene::live(50, 0).paused();

    for size in sizes() {
        assert_contains(
            &scene.text(size),
            &["● PAUSED", "space resume"],
            &format!("{size:?}"),
        );
    }
}

#[test]
fn the_url_hides_its_query_and_never_pushes_the_rest_out() {
    let mut scene = Scene::live(50, 0);
    scene.config.url =
        "http://example.com/a/very/long/path/to/the/status/page/of/nginx?token=secret".to_string();

    assert!(!scene.text((160, 45)).contains("secret"));

    assert_contains(
        &scene.text((80, 40)),
        &["● LIVE  http://", "…", "accepted 21,349 │"],
        "long url",
    );

    let scene = scene.down("not a stub_status page");
    assert_contains(
        &scene.text((80, 40)),
        &[
            "http://",
            "…",
            "not a stub_status page · last reading 12s ago",
        ],
        "long url",
    );
}

#[test]
fn the_smallest_layout_shows_the_longest_problem() {
    let scene = Scene::connecting().down("not a stub_status page");

    assert_contains(
        &scene.text((26, 6)),
        &["● DOWN", "not a stub_status page", "requests/s –"],
        "26x6",
    );
}

#[test]
fn the_header_border_is_red_only_while_there_is_an_error() {
    let live = Scene::live(50, 0);
    assert_eq!(live.draw((80, 40))[(0, 0)].fg, palette().border);

    let down = live.down("connection refused");
    for size in sizes() {
        assert_eq!(down.draw(size)[(0, 0)].fg, palette().error, "{size:?}");
    }
}

#[test]
fn the_lower_graphs_end_on_the_same_row() {
    let scene = Scene::live(50, 0);
    let lowest_color = palette().gradient(0.0);

    for size in [(100, 50), (80, 40)] {
        let buffer = scene.draw(size);
        let last_row = |columns: std::ops::Range<u16>| {
            let is_graph = |x, y| buffer[(x, y)].fg == lowest_color;
            (0..size.1).rfind(|y| columns.clone().any(|x| is_graph(x, *y)))
        };
        let half = size.0 / 2;
        assert_eq!(last_row(0..half), last_row(half..size.0), "{size:?}");
    }
}

#[test]
fn only_rates_always_have_a_decimal() {
    for (requests, expected) in [(0, "max  0.0"), (1, "max  1.0"), (50, "max 50.0")] {
        let text = Scene::live(requests, 0).text((100, 50));

        assert_contains(&text, &[expected, &format!("max {requests:>4} ")], expected);
    }
    assert_contains(&Scene::live(50, 3).text((100, 50)), &[" 3.0 │"], "dropped");
}

#[test]
fn red_only_means_errors_or_dropped_connections() {
    let error = palette().error;
    for (name, scene) in scenes() {
        let dropped = scene.metrics.dropped.current();
        let expected = scene.metrics.problem().is_some() || dropped > Some(0.0);
        for size in sizes().filter(|size| *size != (26, 6)) {
            assert_eq!(
                has_color(&scene.draw(size), error),
                expected,
                "{name} {size:?}"
            );
        }
    }
}

#[test]
fn low_traffic_stays_low_and_green() {
    let scene = Scene::live(1, 0);
    let (text, muted) = (palette().text, palette().muted);

    for size in FULL_SIZES {
        let buffer = scene.draw(size);
        let graph: Vec<_> = buffer
            .content
            .iter()
            .filter(|cell| {
                ('\u{2801}'..='\u{28ff}').contains(&cell.symbol().chars().next().unwrap())
            })
            .filter(|cell| ![text, muted, palette().connections].contains(&cell.fg))
            .collect();
        assert!(!graph.is_empty(), "{size:?}");
        for cell in graph {
            let Color::Rgb(red, green, _) = cell.fg else {
                panic!("{size:?}: {:?}", cell.fg);
            };
            assert!(red < green, "{size:?}: {:?}", cell.fg);
        }
    }
}

#[test]
fn a_busy_graph_reaches_the_soft_red() {
    let buffer = Scene::live(50, 0).draw((100, 50));
    let soft_red = palette().gradient(1.0);
    let below_header = &buffer.content[300..];

    assert!(has_color(&buffer, palette().gradient(0.0)));
    assert!(below_header.iter().any(|cell| cell.fg == soft_red));
}

#[test]
fn with_a_log_the_header_shows_its_path_and_the_session() {
    let mut scene = Scene::file().running(50, 0);
    let session = "accepted 19,950 this session │";

    for (size, expected) in [
        (
            (100, 50),
            ["● LIVE  /var/log/nginx/nginx-monitor.log ", session],
        ),
        ((80, 24), ["● LIVE  /var/log/nginx/", session]),
        ((60, 30), ["● LIVE  /var/", session]),
        ((50, 24), ["● LIVE ", session]),
        ((49, 60), ["● LIVE ", session]),
        ((30, 8), ["● LIVE ", "accepted 19,950 │"]),
    ] {
        assert_contains(&scene.text(size), &expected, &format!("{size:?}"));
    }

    scene.config.log = "/logs/a?b#c.log".to_string();
    assert_contains(
        &scene.text((100, 50)),
        &["● LIVE  /logs/a?b#c.log "],
        "path",
    );
}

#[test]
fn with_a_log_the_accepted_connections_start_at_zero() {
    let connecting = Scene::file();
    let started = Scene::file().read(1, Ok(QUIET), Ok(each(0)));

    for size in FULL_SIZES {
        let context = format!("{size:?}");
        let expected = ["● CONNECTING", "accepted – this session │"];
        assert_contains(&connecting.text(size), &expected, &context);
        let expected = ["● LIVE", "accepted 0 this session │"];
        assert_contains(&started.text(size), &expected, &context);
    }
}

#[test]
fn only_with_a_log_the_figures_of_all_nginx_say_so() {
    for (name, scene) in scenes() {
        let (panels, total) = match scene.config.source {
            Source::Endpoint => (0, 0),
            Source::File => (1, 2),
        };
        for size in FULL_SIZES {
            let text = scene.text(size);
            let context = format!("{name} {size:?}\n{text}");

            assert_eq!(text.matches("─ all nginx ╯").count(), panels, "{context}");
            assert_eq!(text.matches("all nginx").count(), total, "{context}");
        }
    }
}

#[test]
fn with_a_log_large_figures_fit() {
    let scene = Scene::file().at_peak();

    for size in FULL_SIZES {
        assert_contains(
            &scene.text(size),
            &["309M", "1.0M", "accepted 123,291,000,000 this session │"],
            &format!("{size:?}"),
        );
    }
}

#[test]
fn the_problem_of_the_log_is_always_readable() {
    for error in ["log has another format", "log permission denied"] {
        let started = Scene::file().running(50, 0).log_down(error);
        let never = Scene::file().log_down(error).paused();

        for size in sizes() {
            let context = format!("{error} {size:?}");
            assert_contains(&started.text(size), &["● DOWN", error], &context);
            assert_contains(&never.text(size), &["● PAUSED", error], &context);
        }
        for size in FULL_SIZES {
            let expected = [&format!("{error} · "), "12s ago │"];
            assert_contains(&started.text(size), &expected, &format!("{size:?}"));
        }
    }
}

#[test]
fn a_log_without_endpoint_is_live_and_shows_the_problem() {
    for error in ["not a stub_status page", "connection refused", "HTTP 503"] {
        let scene = Scene::file().running(50, 0).down(error);
        let prefixed = format!("endpoint: {error}");

        for size in sizes() {
            let expected = ["● LIVE", error];
            assert_contains(&scene.text(size), &expected, &format!("{size:?}"));
        }
        for size in FULL_SIZES {
            assert_contains(&scene.text(size), &[&prefixed], &format!("{size:?}"));
        }
        for size in [(100, 50), (80, 40), (80, 24)] {
            let detailed = format!("{prefixed} · last reading 12s ago │");
            assert_contains(&scene.text(size), &[&detailed], &format!("{size:?}"));
        }
    }
}

#[test]
fn the_menu_is_read_whole_over_the_monitor() {
    for (combination, visible) in COMBINATIONS.into_iter().enumerate() {
        let selected = combination % 4;
        let (scene, source) = match combination % 2 {
            0 => (Scene::file().at_peak(), "file"),
            _ => (Scene::live(50, 3).paused(), "endpoint"),
        };
        let scene = scene.showing(visible);
        let [requests, connections, new_connections, source] = menu_rows(visible, selected, source);
        let expected = [
            " sections",
            &requests,
            &connections,
            &new_connections,
            "",
            " source",
            &source,
            "",
            " ↑↓ move  space change  m close",
        ];
        for size in MENU_SIZES {
            let context = format!("{size:?} {visible:?} {selected}");
            let monitor = scene.draw_under(size, &palette(), true, |_| {});

            let buffer = scene.draw_menu(size, &menu_at(selected), &palette());

            assert_eq!(menu_lines(&buffer), expected, "{context}");
            let area = menu_area(&buffer).unwrap();
            let right = size.0 - area.right();
            let bottom = size.1 - area.bottom();
            assert!(area.x.abs_diff(right) <= 1, "{context}: {area}");
            assert!(area.y.abs_diff(bottom) <= 1, "{context}: {area}");
            for position in buffer.area.positions() {
                if !area.contains(position) {
                    assert_eq!(buffer[position], monitor[position], "{context} {position}");
                }
            }
        }
    }
}

#[test]
fn a_small_menu_leaves_out_the_headings_and_the_help() {
    for (combination, visible) in COMBINATIONS.into_iter().enumerate() {
        let selected = combination % 4;
        let scene = Scene::file().showing(visible);
        for size in SMALL_MENU_SIZES {
            let buffer = scene.draw_menu(size, &menu_at(selected), &palette());

            assert_eq!(
                menu_lines(&buffer),
                menu_rows(visible, selected, "source file"),
                "{size:?} {visible:?}"
            );
        }
    }
}

#[test]
fn the_footer_shows_the_keys_of_the_open_menu() {
    let scene = Scene::live(50, 0);

    for size in FULL_SIZES.into_iter().chain([(30, 8)]) {
        let buffer = scene.draw_menu(size, &Menu::default(), &palette());
        let last = rows(&buffer).pop().unwrap();
        assert_contains(&last, &["q quit", "m close"], &format!("{size:?}"));
        assert!(!last.contains("pause"), "{size:?}: {last}");
    }
}

#[test]
fn the_menu_has_its_own_accent() {
    let palette = palette();
    let accent = palette.settings;

    for (name, scene) in scenes() {
        for size in sizes() {
            assert!(!has_color(&scene.draw(size), accent), "{name} {size:?}");
        }
    }
    for size in MENU_SIZES.into_iter().chain(SMALL_MENU_SIZES) {
        let buffer = Scene::file().draw_menu(size, &Menu::default(), &palette);
        let area = menu_area(&buffer).unwrap();

        assert_eq!(buffer[(area.x, area.y)].fg, accent, "{size:?}");
        assert_eq!(buffer[(area.x + 2, area.y)].fg, accent, "{size:?}");
    }
}

#[test]
fn the_selected_and_the_hidden_rows_stand_out_with_and_without_colors() {
    let scene = Scene::live(50, 0).showing(&[Connections, NewConnections]);
    let colors = palette();
    let monochrome = Palette::new(ColorMode::Monochrome);

    for (palette, name_colors) in [
        (
            &colors,
            [colors.muted, colors.settings, colors.text, colors.text],
        ),
        (&monochrome, [Color::Reset; 4]),
    ] {
        let buffer = scene.draw_menu((80, 40), &menu_at(1), palette);
        let area = menu_area(&buffer).unwrap();
        let lines = menu_lines(&buffer);
        for (line, column, selected, color) in [
            (1, 6, false, name_colors[0]),
            (2, 6, true, name_colors[1]),
            (3, 6, false, name_colors[2]),
            (6, 4, false, name_colors[3]),
        ] {
            let name = &buffer[(area.x + column, area.y + 1 + line)];
            let text = &lines[usize::from(line)];

            assert_eq!(text.contains('›'), selected, "{text}");
            assert_eq!(name.modifier.contains(Modifier::BOLD), selected, "{text}");
            assert_eq!(name.fg, color, "{text}");
        }
        assert!(
            lines[1].contains('○') && lines[2].contains('●'),
            "{lines:?}"
        );
    }
}

#[test]
fn the_menu_says_when_the_settings_are_not_saved() {
    let scene = Scene::live(50, 0);
    let (palette, menu) = (palette(), Menu::default());

    for size in MENU_SIZES.into_iter().chain(SMALL_MENU_SIZES) {
        let saved = scene.draw_menu(size, &menu, &palette);
        let unsaved = scene.draw_under(size, &palette, true, |frame| {
            menu.draw(frame, &scene.config, &palette, false);
        });

        let problem = " settings not saved ";
        assert!(!rows(&saved).concat().contains(problem), "{size:?}");
        assert!(rows(&unsaved).concat().contains(problem), "{size:?}");
        assert!(!has_color(&saved, palette.error), "{size:?}");
        assert!(has_color(&unsaved, palette.error), "{size:?}");
        assert_eq!(menu_lines(&saved), menu_lines(&unsaved), "{size:?}");
    }
}

#[test]
fn the_menu_opens_at_any_size_where_the_monitor_does() {
    let scene = Scene::connecting();

    for width in 1..=60 {
        for height in 1..=30 {
            let buffer = scene.draw_menu((width, height), &Menu::default(), &palette());
            let fits = width >= 26 && height >= 6;
            assert_eq!(menu_area(&buffer).is_some(), fits, "{width}x{height}");
        }
    }
}

#[test]
fn a_tiny_terminal_says_so() {
    for size in [(20, 5), (25, 40), (100, 5)] {
        let words = Scene::peak().text(size).replace('\n', " ");

        assert!(words.contains("Terminal too small"), "{size:?}: {words}");
    }
}

#[test]
fn no_size_panics() {
    let error = "not a stub_status page";
    let scenes = &[Scene::peak(), Scene::file().at_peak()].map(|scene| scene.down(error));
    let partial = &[1, 2, 3, 4, 5, 6].map(|combination| {
        let scene = Scene::file().at_peak().down(error);
        scene.showing(COMBINATIONS[combination])
    });

    thread::scope(|scope| {
        for width in 1..=170 {
            scope.spawn(move || {
                for height in 1..=60 {
                    for scene in scenes {
                        scene.draw((width, height));
                    }
                    let turn = usize::from(width + height) % partial.len();
                    partial[turn].draw((width, height));
                }
            });
        }
    });
}
