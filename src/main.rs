use std::{
    env,
    io::{self, IsTerminal, stdout},
    ops::ControlFlow,
    panic,
    path::PathBuf,
    process::{self, ExitCode},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    args::{self, Command, Config, Section, Source},
    config,
    fetch::{self, Change},
    menu::{Item, Menu},
    metrics::{Metrics, Reading},
    palette::{self, Palette},
    ui::{self, View},
};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::{
        cursor::Show,
        event::{self, Event, KeyCode, KeyModifiers},
        execute,
        style::force_color_output,
    },
};

const REDRAW: Duration = Duration::from_millis(500);
const ESCAPE_DELAY: Duration = Duration::from_millis(100);
const EXIT_DEADLINE: Duration = Duration::from_millis(500);

enum Message {
    Reading(Instant, Reading),
    Input(io::Result<Event>),
}

#[derive(Default)]
struct Escape {
    deadline: Option<Instant>,
}

impl Escape {
    fn press(&mut self, code: KeyCode, at: Instant) {
        self.deadline = (code == KeyCode::Esc).then(|| at + ESCAPE_DELAY);
    }

    fn left(&self, now: Instant) -> Option<Duration> {
        Some(self.deadline?.saturating_duration_since(now))
    }
}

fn main() -> ExitCode {
    let settings = config::path(variable);
    let mut config = Config::default();
    if let Some(path) = &settings {
        config::load(path, &mut config);
    }
    let args = env::args_os().skip(1);
    let args = args.map(|arg| arg.to_string_lossy().into_owned());
    let config = match args::parse(config, args) {
        Ok(Command::Run(config)) => config,
        Ok(Command::Help) => {
            print!("{}", args::HELP);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("nginx-monitor {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("nginx-monitor: {error}");
            return ExitCode::from(2);
        }
    };
    if !stdout().is_terminal() {
        eprintln!("nginx-monitor: standard output is not a terminal");
        return ExitCode::FAILURE;
    }
    let result = start().and_then(|mut terminal| run(&mut terminal, config, settings));
    restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("nginx-monitor: {error}");
            ExitCode::FAILURE
        }
    }
}

fn variable(name: &str) -> Option<String> {
    env::var(name).ok()
}

fn start() -> io::Result<DefaultTerminal> {
    force_color_output(true);
    let print_panic = panic::take_hook();
    ctrlc::set_handler(|| {
        thread::spawn(|| {
            thread::sleep(EXIT_DEADLINE);
            process::exit(0);
        });
        let _lock = stdout().lock();
        restore();
        process::exit(0);
    })
    .map_err(io::Error::other)?;
    let terminal = ratatui::try_init()?;
    panic::set_hook(Box::new(move |info| {
        let _lock = stdout().lock();
        restore();
        print_panic(info);
        process::exit(101);
    }));
    Ok(terminal)
}

fn restore() {
    let _ = ratatui::try_restore();
    let _ = execute!(stdout(), Show);
}

struct App {
    config: Config,
    settings: Option<PathBuf>,
    is_saved: bool,
    changes: Sender<Change>,
    metrics: Metrics,
    frozen: Option<(Metrics, Instant)>,
    menu: Option<Menu>,
}

impl App {
    fn new(config: Config, settings: Option<PathBuf>, changes: Sender<Change>) -> Self {
        Self {
            metrics: Metrics::new(config.source),
            config,
            settings,
            is_saved: true,
            changes,
            frozen: None,
            menu: None,
        }
    }

    fn draw(&self, frame: &mut Frame, palette: &Palette) {
        let (metrics, now) = match &self.frozen {
            Some((metrics, at)) => (metrics, *at),
            None => (&self.metrics, Instant::now()),
        };
        let view = View {
            config: &self.config,
            metrics,
            paused: self.frozen.is_some(),
            in_menu: self.menu.is_some(),
            now,
            palette,
        };
        ui::draw(frame, &view);
        if let Some(menu) = &self.menu {
            menu.draw(frame, &self.config, palette, self.is_saved);
        }
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) -> ControlFlow<()> {
        match (code, &mut self.menu) {
            (KeyCode::Char('q'), _) => return ControlFlow::Break(()),
            (KeyCode::Char('c'), _) if modifiers == KeyModifiers::CONTROL => {
                return ControlFlow::Break(());
            }
            (KeyCode::Char(' '), _) if !modifiers.is_empty() => {}
            (KeyCode::Char('m'), menu) => *menu = menu.is_none().then(Menu::default),
            (KeyCode::Up, Some(menu)) => menu.up(),
            (KeyCode::Down, Some(menu)) => menu.down(),
            (KeyCode::Char(' ') | KeyCode::Enter, Some(menu)) => match menu.selected() {
                Item::Section(section) => self.toggle_section(section),
                Item::Source => self.change_source(),
            },
            (KeyCode::Char(' '), None) => {
                self.frozen = match self.frozen {
                    Some(_) => None,
                    None => Some((self.metrics.clone(), Instant::now())),
                }
            }
            _ => {
                if let Some(interval) = next_interval(code, self.config.interval) {
                    self.change_interval(interval);
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn escape(&mut self) -> ControlFlow<()> {
        match self.menu.take() {
            Some(_) => ControlFlow::Continue(()),
            None => ControlFlow::Break(()),
        }
    }

    fn toggle_section(&mut self, section: Section) {
        let before = self.config.sections;
        self.config.sections.toggle(section);
        if self.config.sections != before {
            self.save("sections", &args::format_sections(self.config.sections));
        }
    }

    fn change_source(&mut self) {
        let source = match self.config.source {
            Source::Endpoint => Source::File,
            Source::File => Source::Endpoint,
        };
        self.config.source = source;
        self.metrics = Metrics::new(source);
        self.frozen = None;
        let _ = self.changes.send(Change::Source(source));
        self.save("source", args::format_source(source));
    }

    fn change_interval(&mut self, interval: Duration) {
        self.config.interval = interval;
        let _ = self.changes.send(Change::Interval(interval));
        self.save("interval", &args::format_interval(interval));
    }

    fn save(&mut self, name: &str, value: &str) {
        let path = self.settings.as_deref();
        self.is_saved = path.is_some_and(|path| config::save(path, name, value).is_ok());
    }
}

fn run(
    terminal: &mut DefaultTerminal,
    config: Config,
    settings: Option<PathBuf>,
) -> io::Result<()> {
    let palette = Palette::new(palette::detect(config.color, variable));
    let (messages, changes) = listen(&config);
    let mut app = App::new(config, settings, changes);
    let mut escape = Escape::default();
    loop {
        terminal.draw(|frame| app.draw(frame, &palette))?;

        let wait = escape.left(Instant::now()).unwrap_or(REDRAW);
        let first = messages.recv_timeout(wait).ok();
        for message in first.into_iter().chain(messages.try_iter()) {
            match message {
                Message::Reading(at, reading) => app.metrics.record(at, reading),
                Message::Input(event) => {
                    let Some((code, modifiers)) = key(&event?) else {
                        continue;
                    };
                    escape.press(code, Instant::now());
                    if app.press(code, modifiers).is_break() {
                        return Ok(());
                    }
                }
            }
        }
        if escape.left(Instant::now()) == Some(Duration::ZERO) {
            escape = Escape::default();
            if app.escape().is_break() {
                return Ok(());
            }
        }
    }
}

fn next_interval(code: KeyCode, interval: Duration) -> Option<Duration> {
    match code {
        KeyCode::Left | KeyCode::Char('-') => args::shorter(interval),
        KeyCode::Right | KeyCode::Char('+') => args::longer(interval),
        _ => None,
    }
}

fn key(event: &Event) -> Option<(KeyCode, KeyModifiers)> {
    let key = event.as_key_press_event()?;
    Some((key.code, key.modifiers))
}

fn listen(config: &Config) -> (Receiver<Message>, Sender<Change>) {
    let (sender, messages) = mpsc::channel();
    let (change, changes) = mpsc::channel();
    let config = config.clone();
    let readings = sender.clone();
    thread::spawn(move || {
        fetch::poll(&config, &changes, |at, reading| {
            let _ = readings.send(Message::Reading(at, reading));
        })
    });
    thread::spawn(move || {
        loop {
            let event = event::read();
            let failed = event.is_err();
            if sender.send(Message::Input(event)).is_err() || failed {
                return;
            }
        }
    });
    (messages, change)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use nginx_monitor::{palette::ColorMode, status::Status};
    use ratatui::{
        Terminal,
        backend::TestBackend,
        crossterm::event::{KeyEvent, KeyEventKind},
    };

    use super::*;

    const MOMENT: Duration = Duration::from_millis(99);
    const SPACE: KeyCode = KeyCode::Char(' ');
    const MENU: KeyCode = KeyCode::Char('m');
    const TO_SOURCE: [KeyCode; 4] = [MENU, KeyCode::Down, KeyCode::Down, KeyCode::Down];

    fn app() -> (App, Receiver<Change>) {
        let (sender, changes) = mpsc::channel();
        (App::new(Config::default(), None, sender), changes)
    }

    fn press(app: &mut App, codes: &[KeyCode]) -> ControlFlow<()> {
        codes
            .iter()
            .try_for_each(|code| app.press(*code, KeyModifiers::NONE))
    }

    fn reading() -> Reading {
        Reading::Endpoint(Ok(Status {
            active: 1,
            accepts: 1,
            handled: 1,
            requests: 1,
            reading: 0,
            writing: 1,
            waiting: 0,
        }))
    }

    fn after(events: &[(KeyCode, KeyEventKind, Duration)]) -> (Escape, Instant) {
        let mut escape = Escape::default();
        let mut now = Instant::now();
        for (code, kind, elapsed) in events {
            let event = KeyEvent::new_with_kind(*code, KeyModifiers::NONE, *kind);
            if let Some((code, _)) = key(&Event::Key(event)) {
                escape.press(code, now);
            }
            now += *elapsed;
        }
        (escape, now)
    }

    #[test]
    fn escape_acts_after_its_delay() {
        let (escape, now) = after(&[(KeyCode::Esc, KeyEventKind::Press, MOMENT)]);

        assert_eq!(escape.left(now), Some(ESCAPE_DELAY - MOMENT));
        assert_eq!(escape.left(now + MOMENT), Some(Duration::ZERO));
    }

    #[test]
    fn releasing_escape_does_not_stop_it() {
        let (escape, now) = after(&[
            (KeyCode::Esc, KeyEventKind::Press, MOMENT),
            (KeyCode::Esc, KeyEventKind::Release, MOMENT),
        ]);

        assert_eq!(escape.left(now), Some(Duration::ZERO));
    }

    #[test]
    fn a_second_escape_starts_over() {
        let (escape, now) = after(&[
            (KeyCode::Esc, KeyEventKind::Press, MOMENT),
            (KeyCode::Esc, KeyEventKind::Press, MOMENT),
        ]);

        assert_eq!(escape.left(now), Some(ESCAPE_DELAY - MOMENT));
    }

    #[test]
    fn a_split_arrow_is_not_an_escape() {
        for introducer in ['[', 'O'] {
            let (escape, now) = after(&[
                (KeyCode::Esc, KeyEventKind::Press, MOMENT),
                (KeyCode::Char(introducer), KeyEventKind::Press, MOMENT),
                (KeyCode::Char('D'), KeyEventKind::Press, MOMENT),
            ]);

            assert_eq!(escape.left(now), None);
        }
    }

    #[test]
    fn arrows_and_signs_change_the_interval() {
        let second = Duration::from_secs(1);
        let (half, double) = (second / 2, second * 2);

        for (code, interval) in [
            (KeyCode::Left, Some(half)),
            (KeyCode::Char('-'), Some(half)),
            (KeyCode::Right, Some(double)),
            (KeyCode::Char('+'), Some(double)),
            (KeyCode::Up, None),
        ] {
            assert_eq!(next_interval(code, second), interval, "{code:?}");
        }
    }

    #[test]
    fn space_pauses_only_with_the_menu_closed() {
        let (mut app, _changes) = app();

        let _ = press(&mut app, &[MENU, SPACE]);
        assert!(app.frozen.is_none());
        let _ = press(&mut app, &[MENU, SPACE]);
        assert!(app.menu.is_none() && app.frozen.is_some());
        let _ = press(&mut app, &[MENU, SPACE, KeyCode::Enter, MENU]);
        assert!(app.menu.is_none() && app.frozen.is_some());
        let _ = press(&mut app, &[SPACE]);
        assert!(app.frozen.is_none());
    }

    #[test]
    fn only_space_alone_pauses_or_changes() {
        let (mut app, _changes) = app();
        let held = [
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
            KeyModifiers::SHIFT,
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ];

        for modifiers in held {
            assert!(app.press(SPACE, modifiers).is_continue());
            assert!(app.frozen.is_none(), "{modifiers:?}");
        }
        let _ = press(&mut app, &[MENU]);
        for modifiers in held {
            assert!(app.press(SPACE, modifiers).is_continue());
            assert!(app.menu.is_some(), "{modifiers:?}");
            assert_eq!(app.config, Config::default(), "{modifiers:?}");
        }
    }

    #[test]
    fn the_menu_keys_do_nothing_with_the_menu_closed() {
        let (mut app, changes) = app();

        let _ = press(&mut app, &[KeyCode::Up, KeyCode::Down, KeyCode::Enter]);

        assert_eq!(app.config, Config::default());
        assert!(app.menu.is_none() && app.frozen.is_none());
        assert!(changes.try_recv().is_err());
    }

    #[test]
    fn the_menu_changes_the_sections() {
        let (mut app, _changes) = app();
        let shown = |app: &App| args::format_sections(app.config.sections);

        let _ = press(&mut app, &[MENU, KeyCode::Down, SPACE]);
        assert_eq!(shown(&app), "requests,new-connections");
        let _ = press(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        assert_eq!(shown(&app), "new-connections");
        let _ = press(&mut app, &[KeyCode::Down, KeyCode::Down, SPACE]);
        assert_eq!(shown(&app), "new-connections");
        let _ = press(&mut app, &[MENU, MENU, SPACE]);
        assert_eq!(shown(&app), "requests,new-connections");
    }

    #[test]
    fn changing_the_source_starts_over() {
        let (mut app, changes) = app();
        app.metrics.record(Instant::now(), reading());
        let _ = press(&mut app, &[SPACE]);

        let _ = press(&mut app, &TO_SOURCE);
        assert!(app.frozen.is_some());
        let _ = press(&mut app, &[SPACE]);
        app.metrics.record(Instant::now(), reading());

        assert_eq!(app.config.source, Source::File);
        assert!(app.frozen.is_none() && app.menu.is_some());
        assert!(app.metrics.feed.updated_at.is_none());
        assert!(app.metrics.status.is_none());

        let _ = press(&mut app, &[KeyCode::Enter]);
        app.metrics.record(Instant::now(), reading());

        assert_eq!(app.config.source, Source::Endpoint);
        assert!(app.metrics.feed.updated_at.is_some());
        let changes: Vec<_> = changes.try_iter().collect();
        assert!(matches!(
            changes[..],
            [
                Change::Source(Source::File),
                Change::Source(Source::Endpoint)
            ]
        ));
    }

    #[test]
    fn changing_the_source_changes_every_panel() {
        let palette = Palette::new(ColorMode::TrueColor);
        let (mut app, _changes) = app();
        let mut terminal = Terminal::new(TestBackend::new(100, 50)).unwrap();

        for (shown, hidden) in [
            (
                ["nginx-monitor · file", "in progress"],
                [" connections ", "dropped"],
            ),
            (
                ["nginx-monitor · endpoint", " connections "],
                ["in progress", "this session"],
            ),
        ] {
            app.metrics.record(Instant::now(), reading());
            let _ = press(&mut app, &TO_SOURCE);
            let _ = press(&mut app, &[SPACE, MENU]);
            terminal.draw(|frame| app.draw(frame, &palette)).unwrap();

            let screen = terminal.backend().to_string();
            assert!(shown.iter().all(|text| screen.contains(text)), "{screen}");
            assert!(!hidden.iter().any(|text| screen.contains(text)), "{screen}");
        }
    }

    #[test]
    fn the_interval_changes_with_the_menu_open_and_in_pause() {
        let (mut app, changes) = app();

        let _ = press(&mut app, &[SPACE, MENU, KeyCode::Left, KeyCode::Char('-')]);

        assert_eq!(app.config.interval, Duration::from_millis(200));
        assert!(app.menu.is_some() && app.frozen.is_some());
        assert_eq!(changes.try_iter().count(), 2);
    }

    #[test]
    fn the_program_quits_with_the_menu_open() {
        let (mut app, _changes) = app();
        let _ = press(&mut app, &[MENU]);

        let keys = [
            (KeyCode::Char('q'), KeyModifiers::NONE),
            (KeyCode::Char('c'), KeyModifiers::CONTROL),
        ];
        for (code, modifiers) in keys {
            assert!(app.press(code, modifiers).is_break());
        }
        for code in [KeyCode::Char('c'), KeyCode::Esc, SPACE, MENU] {
            assert!(app.press(code, KeyModifiers::NONE).is_continue());
        }
    }

    #[test]
    fn escape_closes_the_menu_and_then_quits() {
        let (mut app, _changes) = app();
        let _ = press(&mut app, &[MENU]);

        assert!(app.escape().is_continue());
        assert!(app.menu.is_none());
        assert!(app.escape().is_break());
    }

    #[test]
    fn each_change_saves_only_its_line() {
        let root = env::temp_dir().join(format!("nginx-monitor-app-{}", process::id()));
        let path = root.join("config");
        let saved = || fs::read_to_string(&path).unwrap_or_default();
        let (mut app, _changes) = app();
        app.config.set("sections", "requests").unwrap();
        app.settings = Some(path.clone());

        let _ = press(&mut app, &[MENU, SPACE]);
        assert_eq!(saved(), "");
        let _ = press(&mut app, &[KeyCode::Left]);
        assert_eq!(saved(), "interval=0.5\n");
        let _ = press(&mut app, &TO_SOURCE[1..]);
        let _ = press(&mut app, &[SPACE]);
        assert_eq!(saved(), "interval=0.5\nsource=file\n");
        let _ = press(&mut app, &[KeyCode::Up, SPACE]);
        assert_eq!(
            saved(),
            "interval=0.5\nsource=file\nsections=requests,new-connections\n"
        );
        assert!(app.is_saved);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_save_is_known_until_one_works() {
        let root = env::temp_dir().join(format!("nginx-monitor-failed-{}", process::id()));
        let (mut app, _changes) = app();
        assert!(app.is_saved);

        let _ = press(&mut app, &[KeyCode::Left]);
        assert!(!app.is_saved);
        app.settings = Some(root.join("config"));
        let _ = press(&mut app, &[KeyCode::Left]);
        assert!(app.is_saved);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keys_and_readings_mix_at_any_size() {
        let palette = Palette::new(ColorMode::TrueColor);
        let keys = [MENU, KeyCode::Down, SPACE, KeyCode::Left, MENU, SPACE];

        for (width, height) in [(1, 1), (20, 5), (26, 6), (30, 8), (100, 50)] {
            let (mut app, _changes) = app();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for key in keys.iter().chain(&TO_SOURCE).chain(&[SPACE, SPACE]) {
                app.metrics.record(Instant::now(), reading());
                assert!(press(&mut app, &[*key]).is_continue());
                terminal.draw(|frame| app.draw(frame, &palette)).unwrap();
            }

            assert!(!app.config.sections.shows(Section::Connections));
            assert_eq!(app.config.interval, Duration::from_millis(500));
            assert_eq!(app.config.source, Source::Endpoint);
        }
    }
}
