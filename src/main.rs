use std::{
    env,
    io::{self, IsTerminal, stdout},
    panic,
    path::Path,
    process::{self, ExitCode},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    args::{self, Command, Config},
    config,
    fetch::{self, Change},
    metrics::Metrics,
    palette::{self, Palette},
    status::Status,
    ui::{self, View},
};
use ratatui::{
    DefaultTerminal,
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
    Reading(Instant, Result<Status, String>),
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
    let result = start().and_then(|mut terminal| run(&mut terminal, config, settings.as_deref()));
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

fn run(
    terminal: &mut DefaultTerminal,
    mut config: Config,
    settings: Option<&Path>,
) -> io::Result<()> {
    let palette = Palette::new(palette::detect(config.color, variable));
    let (messages, changes) = listen(&config);
    let mut metrics = Metrics::default();
    let mut frozen: Option<(Metrics, Instant)> = None;
    let mut escape = Escape::default();
    loop {
        let (metrics_shown, now) = match &frozen {
            Some((metrics, at)) => (metrics, *at),
            None => (&metrics, Instant::now()),
        };
        let view = View {
            metrics: metrics_shown,
            url: &config.url,
            interval: config.interval,
            paused: frozen.is_some(),
            now,
            palette: &palette,
        };
        terminal.draw(|frame| ui::draw(frame, &view))?;

        let wait = escape.left(Instant::now()).unwrap_or(REDRAW);
        let first = messages.recv_timeout(wait).ok();
        for message in first.into_iter().chain(messages.try_iter()) {
            match message {
                Message::Reading(at, result) => metrics.record(at, result),
                Message::Input(event) => {
                    let Some((code, modifiers)) = key(&event?) else {
                        continue;
                    };
                    escape.press(code, Instant::now());
                    match (code, modifiers) {
                        (KeyCode::Char('q'), _) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                            return Ok(());
                        }
                        (KeyCode::Char(' '), _) => {
                            frozen = match frozen {
                                Some(_) => None,
                                None => Some((metrics.clone(), Instant::now())),
                            }
                        }
                        _ => {
                            if let Some(interval) = next_interval(code, config.interval) {
                                config.interval = interval;
                                let _ = changes.send(Change::Interval(interval));
                                if let Some(path) = settings {
                                    let value = args::format_interval(interval);
                                    let _ = config::save(path, "interval", &value);
                                }
                            }
                        }
                    }
                }
            }
        }
        if escape.left(Instant::now()) == Some(Duration::ZERO) {
            return Ok(());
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
    let (url, interval) = (config.url.clone(), config.interval);
    let readings = sender.clone();
    thread::spawn(move || {
        fetch::poll(&url, interval, &changes, |at, result| {
            let _ = readings.send(Message::Reading(at, result));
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
    use ratatui::crossterm::event::{KeyEvent, KeyEventKind};

    use super::*;

    const MOMENT: Duration = Duration::from_millis(99);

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
}
