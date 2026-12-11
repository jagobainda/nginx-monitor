use std::{
    env,
    io::{self, IsTerminal, stdout},
    panic,
    process::{self, ExitCode},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    args::{self, Command, Config},
    fetch,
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
const EXIT_DEADLINE: Duration = Duration::from_millis(500);

enum Message {
    Reading(Instant, Result<Status, String>),
    Input(io::Result<Event>),
}

fn main() -> ExitCode {
    let args = env::args_os().skip(1);
    let config = match args::parse(args.map(|arg| arg.to_string_lossy().into_owned())) {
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
    let result = start().and_then(|mut terminal| run(&mut terminal, &config));
    restore();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("nginx-monitor: {error}");
            ExitCode::FAILURE
        }
    }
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

fn run(terminal: &mut DefaultTerminal, config: &Config) -> io::Result<()> {
    let palette = Palette::new(palette::detect(config.color, |name| env::var(name).ok()));
    let messages = listen(config);
    let mut metrics = Metrics::default();
    let mut frozen: Option<(Metrics, Instant)> = None;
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

        let first = messages.recv_timeout(REDRAW).ok();
        for message in first.into_iter().chain(messages.try_iter()) {
            match message {
                Message::Reading(at, result) => metrics.record(at, result),
                Message::Input(event) => match key(&event?) {
                    Some(
                        (KeyCode::Char('q') | KeyCode::Esc, _)
                        | (KeyCode::Char('c'), KeyModifiers::CONTROL),
                    ) => return Ok(()),
                    Some((KeyCode::Char(' '), _)) => {
                        frozen = match frozen {
                            Some(_) => None,
                            None => Some((metrics.clone(), Instant::now())),
                        }
                    }
                    _ => {}
                },
            }
        }
    }
}

fn key(event: &Event) -> Option<(KeyCode, KeyModifiers)> {
    let key = event.as_key_press_event()?;
    Some((key.code, key.modifiers))
}

fn listen(config: &Config) -> Receiver<Message> {
    let (sender, messages) = mpsc::channel();
    let (url, interval) = (config.url.clone(), config.interval);
    let readings = sender.clone();
    thread::spawn(move || {
        fetch::poll(&url, interval, |at, result| {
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
    messages
}
