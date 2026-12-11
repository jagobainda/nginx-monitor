use std::{
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    metrics::Metrics,
    palette::{ColorMode, Palette},
    status::Status,
    ui::{self, View},
};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, style::Color};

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

struct Scene {
    metrics: Metrics,
    now: Instant,
    paused: bool,
    url: &'static str,
    interval: Duration,
}

impl Scene {
    fn connecting() -> Self {
        Self {
            metrics: Metrics::default(),
            now: Instant::now(),
            paused: false,
            url: "http://127.0.0.1:8080/nginx_status",
            interval: Duration::from_secs(1),
        }
    }

    fn live(requests_per_second: u64, dropped_per_second: u64) -> Self {
        let mut scene = Self::connecting();
        for second in 0..400 {
            scene.read(Status {
                active: requests_per_second + 1,
                accepts: 1000 + second * (requests_per_second + dropped_per_second + 1),
                handled: 1000 + second * (requests_per_second + 1),
                requests: 1000 + second * (requests_per_second + 1),
                reading: 0,
                writing: 1,
                waiting: requests_per_second,
            });
        }
        scene
    }

    fn peak() -> Self {
        Self::live(309_000_000, 1_000_000)
    }

    fn maximum() -> Self {
        let mut scene = Self::connecting();
        for count in [0, u64::MAX] {
            scene.read(Status {
                active: count,
                accepts: count,
                handled: count / 2,
                requests: count,
                reading: count,
                writing: count,
                waiting: count,
            });
        }
        scene
    }

    fn down(mut self, error: &str) -> Self {
        self.now += Duration::from_secs(12);
        self.metrics.record(self.now, Err(error.to_string()));
        self
    }

    fn paused(mut self) -> Self {
        self.paused = true;
        self
    }

    fn read(&mut self, status: Status) {
        self.now += Duration::from_secs(1);
        self.metrics.record(self.now, Ok(status));
    }

    fn draw(&self, (width, height): (u16, u16)) -> Buffer {
        let palette = palette();
        let view = View {
            metrics: &self.metrics,
            url: self.url,
            interval: self.interval,
            paused: self.paused,
            now: self.now,
            palette: &palette,
        };
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| ui::draw(frame, &view)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn text(&self, size: (u16, u16)) -> String {
        rows(&self.draw(size)).join("\n")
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
        ("maximum", Scene::maximum()),
        ("peak down", Scene::peak().down("not a stub_status page")),
        ("down", Scene::connecting().down("connection refused")),
        ("paused", Scene::live(50, 0).paused()),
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

    scene.interval = Duration::from_millis(100);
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
fn every_box_is_closed() {
    for (name, scene) in scenes() {
        for size in sizes() {
            let buffer = scene.draw(size);
            let symbol = |x, y| buffer[(x, y)].symbol();
            let mut boxes = 0;
            for position in buffer.area.positions() {
                let (left, top) = (position.x, position.y);
                if symbol(left, top) != "╭" {
                    continue;
                }
                let context = format!("{name} {size:?} box at {left},{top}");
                let right = (left..size.0).find(|x| symbol(*x, top) == "╮");
                let bottom = (top..size.1).find(|y| symbol(left, *y) == "╰");
                let right = right.unwrap_or_else(|| panic!("{context}: no ╮"));
                let bottom = bottom.unwrap_or_else(|| panic!("{context}: no ╰"));
                assert_eq!(symbol(right, bottom), "╯", "{context}");
                for y in top + 1..bottom {
                    assert_eq!(symbol(left, y), "│", "{context} row {y}");
                    assert_eq!(symbol(right, y), "│", "{context} row {y}");
                }
                boxes += 1;
            }
            let expected = if FULL_SIZES.contains(&size) { 4 } else { 1 };
            assert_eq!(boxes, expected, "{name} {size:?}");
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
            let Some((_, accepted)) = row.split_once(" accepted ") else {
                assert!(scene.metrics.error.is_some(), "{context}");
                continue;
            };
            assert!(scene.metrics.error.is_none(), "{context}");
            let figure = accepted.trim_end_matches(" │");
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
    scene.url = "http://example.com/a/very/long/path/to/the/status/page/of/nginx?token=secret";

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
        let expected = scene.metrics.error.is_some() || dropped > Some(0.0);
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
fn a_tiny_terminal_says_so() {
    for size in [(20, 5), (25, 40), (100, 5)] {
        let words = Scene::peak().text(size).replace('\n', " ");

        assert!(words.contains("Terminal too small"), "{size:?}: {words}");
    }
}

#[test]
fn no_size_panics() {
    let scene = &Scene::peak().down("not a stub_status page");

    thread::scope(|scope| {
        for width in 1..=170 {
            scope.spawn(move || {
                for height in 1..=60 {
                    scene.draw((width, height));
                }
            });
        }
    });
}
