use std::time::Duration;

use ureq::http::{Uri, uri::Scheme};

pub const HELP: &str = "\
A small terminal monitor for nginx stub_status

Usage: nginx-monitor [OPTIONS]

Options:
      --url URL           stub_status page [default: http://127.0.0.1:8080/nginx_status]
      --source SOURCE     where everything is read from, endpoint or file [default: endpoint]
      --log PATH          log of the file source [default: /var/log/nginx/nginx-monitor.log]
      --interval SECONDS  pause between readings, 0.1 to 3600 [default: 1]
      --sections LIST     sections shown [default: requests,connections,new-connections]
      --color MODE        auto, truecolor or 256 [default: auto]
  -h, --help              show this help
  -V, --version           show the version

Keys:
  q, Esc, Ctrl+C  quit
  space           pause
  m               settings
  ←, →, -, +      shorten or lengthen the interval
";

const INTERVALS_MS: [u64; 14] = [
    100, 200, 500, 1000, 2000, 5000, 10_000, 30_000, 60_000, 120_000, 300_000, 600_000, 1_800_000,
    3_600_000,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorChoice {
    Auto,
    TrueColor,
    Ansi256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Endpoint,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Requests,
    Connections,
    NewConnections,
}

const SECTIONS: [(Section, &str); 3] = [
    (Section::Requests, "requests"),
    (Section::Connections, "connections"),
    (Section::NewConnections, "new-connections"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sections([bool; 3]);

impl Default for Sections {
    fn default() -> Self {
        Self([true; 3])
    }
}

impl Sections {
    pub fn shows(self, section: Section) -> bool {
        self.0[section as usize]
    }

    pub fn toggle(&mut self, section: Section) {
        let mut toggled = *self;
        toggled.0[section as usize] = !self.shows(section);
        if toggled.0.contains(&true) {
            *self = toggled;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub url: String,
    pub log: String,
    pub source: Source,
    pub interval: Duration,
    pub sections: Sections,
    pub color: ColorChoice,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8080/nginx_status".to_string(),
            log: "/var/log/nginx/nginx-monitor.log".to_string(),
            source: Source::Endpoint,
            interval: Duration::from_secs(1),
            sections: Sections::default(),
            color: ColorChoice::Auto,
        }
    }
}

impl Config {
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        match name {
            "url" => self.url = parse_url(value)?,
            "log" => self.log = parse_log(value)?,
            "source" => self.source = parse_source(value)?,
            "interval" => self.interval = parse_interval(value)?,
            "sections" => self.sections = parse_sections(value)?,
            "color" => self.color = parse_color(value)?,
            _ => return Err("unknown argument, see --help".to_string()),
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(Config),
    Help,
    Version,
}

pub fn parse(
    mut config: Config,
    mut args: impl Iterator<Item = String>,
) -> Result<Command, String> {
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            _ => {}
        }
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, value.to_string()),
            None => (arg.as_str(), args.next().unwrap_or_default()),
        };
        config.set(name.strip_prefix("--").unwrap_or_default(), &value)?;
    }
    Ok(Command::Run(config))
}

pub fn shorter(interval: Duration) -> Option<Duration> {
    let steps = INTERVALS_MS.map(Duration::from_millis);
    steps.into_iter().rfind(|step| *step < interval)
}

pub fn longer(interval: Duration) -> Option<Duration> {
    let steps = INTERVALS_MS.map(Duration::from_millis);
    steps.into_iter().find(|step| *step > interval)
}

pub fn format_interval(interval: Duration) -> String {
    interval.as_secs_f64().to_string()
}

pub fn format_source(source: Source) -> &'static str {
    match source {
        Source::Endpoint => "endpoint",
        Source::File => "file",
    }
}

pub fn format_sections(sections: Sections) -> String {
    let visible = SECTIONS
        .iter()
        .filter(|(section, _)| sections.shows(*section));
    let names: Vec<_> = visible.map(|(_, name)| *name).collect();
    names.join(",")
}

fn parse_url(value: &str) -> Result<String, String> {
    if is_valid_url(value) {
        Ok(value.to_string())
    } else {
        Err("--url must be an http:// URL without credentials".to_string())
    }
}

fn is_valid_url(value: &str) -> bool {
    if value.contains(char::is_control) {
        return false;
    }
    let Ok(uri) = value.parse::<Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let has_valid_port = authority.port().is_some() || authority.as_str() == authority.host();
    uri.scheme() == Some(&Scheme::HTTP)
        && !authority.host().is_empty()
        && !authority.as_str().contains('@')
        && has_valid_port
}

fn parse_log(value: &str) -> Result<String, String> {
    if value.is_empty() || value.contains(char::is_control) {
        Err("--log must be a path without control characters".to_string())
    } else {
        Ok(value.to_string())
    }
}

fn parse_source(value: &str) -> Result<Source, String> {
    match value {
        "endpoint" => Ok(Source::Endpoint),
        "file" => Ok(Source::File),
        _ => Err("--source must be endpoint or file".to_string()),
    }
}

fn parse_interval(value: &str) -> Result<Duration, String> {
    match value.parse::<f64>() {
        Ok(seconds) if (0.1..=3600.0).contains(&seconds) => Ok(Duration::from_secs_f64(seconds)),
        _ => Err("--interval must be a number of seconds from 0.1 to 3600".to_string()),
    }
}

fn parse_sections(value: &str) -> Result<Sections, String> {
    let mut sections = Sections([false; 3]);
    for name in value.split(',') {
        let Some((section, _)) = SECTIONS.iter().find(|(_, known)| *known == name) else {
            let names = format_sections(Sections::default());
            return Err(format!("--sections must be one or more of {names}"));
        };
        sections.0[*section as usize] = true;
    }
    Ok(sections)
}

fn parse_color(value: &str) -> Result<ColorChoice, String> {
    match value {
        "auto" => Ok(ColorChoice::Auto),
        "truecolor" => Ok(ColorChoice::TrueColor),
        "256" => Ok(ColorChoice::Ansi256),
        _ => Err("--color must be auto, truecolor or 256".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(args: &[&str]) -> Result<Command, String> {
        parse(Config::default(), args.iter().map(|arg| arg.to_string()))
    }

    fn config(args: &[&str]) -> Config {
        match parse_all(args) {
            Ok(Command::Run(config)) => config,
            other => panic!("{args:?} gave {other:?}"),
        }
    }

    #[test]
    fn uses_defaults_without_arguments() {
        let expected = Config {
            url: "http://127.0.0.1:8080/nginx_status".to_string(),
            log: "/var/log/nginx/nginx-monitor.log".to_string(),
            source: Source::Endpoint,
            interval: Duration::from_secs(1),
            sections: Sections([true; 3]),
            color: ColorChoice::Auto,
        };

        assert_eq!(config(&[]), expected);
    }

    #[test]
    fn arguments_prevail_over_the_given_config() {
        let mut given = Config::default();
        given.set("interval", "5").unwrap();
        given.set("color", "256").unwrap();

        let args = ["--interval=2".to_string()];
        let Ok(Command::Run(config)) = parse(given, args.into_iter()) else {
            panic!("not a config");
        };

        assert_eq!(config.interval, Duration::from_secs(2));
        assert_eq!(config.color, ColorChoice::Ansi256);
    }

    #[test]
    fn a_bad_value_changes_nothing() {
        let mut config = Config::default();

        for (name, value) in [
            ("interval", "0"),
            ("color", "red"),
            ("source", "File"),
            ("log", ""),
            ("sections", "requests,all"),
            ("--interval", "5"),
        ] {
            assert!(config.set(name, value).is_err(), "{name}");
        }

        assert_eq!(config, Config::default());
    }

    #[test]
    fn an_interval_is_read_back_from_its_text() {
        for (milliseconds, text) in [
            (100, "0.1"),
            (1000, "1"),
            (2500, "2.5"),
            (3_600_000, "3600"),
        ] {
            let interval = Duration::from_millis(milliseconds);

            assert_eq!(format_interval(interval), text);
            assert_eq!(parse_interval(text), Ok(interval));
        }
    }

    #[test]
    fn accepts_separate_and_inline_values() {
        let expected = Config {
            url: "http://example.com/s?a=b".to_string(),
            log: "requests #1.log".to_string(),
            source: Source::File,
            interval: Duration::from_millis(2500),
            sections: Sections([true, false, true]),
            color: ColorChoice::Ansi256,
        };

        let separate = config(&[
            "--url",
            "http://example.com/s?a=b",
            "--log",
            "requests #1.log",
            "--source",
            "file",
            "--interval",
            "2.5",
            "--sections",
            "requests,new-connections",
            "--color",
            "256",
        ]);
        let inline = config(&[
            "--url=http://example.com/s?a=b",
            "--log=requests #1.log",
            "--source=file",
            "--interval=2.5",
            "--sections=requests,new-connections",
            "--color=256",
        ]);

        assert_eq!(separate, expected);
        assert_eq!(inline, expected);
    }

    #[test]
    fn accepts_every_color() {
        for (value, color) in [
            ("auto", ColorChoice::Auto),
            ("truecolor", ColorChoice::TrueColor),
            ("256", ColorChoice::Ansi256),
        ] {
            assert_eq!(config(&["--color", value]).color, color);
        }
    }

    #[test]
    fn accepts_every_source() {
        for (value, source) in [("endpoint", Source::Endpoint), ("file", Source::File)] {
            assert_eq!(config(&["--source", value]).source, source);
            assert_eq!(format_source(source), value);
        }
    }

    #[test]
    fn accepts_any_sections() {
        for (value, sections) in [
            ("requests", [true, false, false]),
            ("connections", [false, true, false]),
            ("new-connections", [false, false, true]),
            ("new-connections,requests,requests", [true, false, true]),
            ("requests,connections,new-connections", [true; 3]),
        ] {
            assert_eq!(config(&["--sections", value]).sections, Sections(sections));
        }
    }

    #[test]
    fn sections_are_read_back_from_their_text() {
        for (sections, text) in [
            ([true; 3], "requests,connections,new-connections"),
            ([true, false, true], "requests,new-connections"),
            ([false, true, false], "connections"),
        ] {
            let sections = Sections(sections);

            assert_eq!(format_sections(sections), text);
            assert_eq!(parse_sections(text), Ok(sections));
        }
    }

    #[test]
    fn the_last_visible_section_cannot_be_hidden() {
        let mut sections = Sections::default();

        sections.toggle(Section::Connections);
        sections.toggle(Section::Requests);
        assert_eq!(sections, Sections([false, false, true]));
        sections.toggle(Section::NewConnections);
        assert_eq!(sections, Sections([false, false, true]));
        sections.toggle(Section::Connections);
        assert_eq!(sections, Sections([false, true, true]));
    }

    #[test]
    fn recognizes_help_and_version() {
        assert_eq!(parse_all(&["--help"]), Ok(Command::Help));
        assert_eq!(parse_all(&["-h"]), Ok(Command::Help));
        assert_eq!(parse_all(&["--version"]), Ok(Command::Version));
        assert_eq!(parse_all(&["--interval", "2", "-V"]), Ok(Command::Version));
    }

    #[test]
    fn limits_the_interval() {
        for (value, milliseconds) in [("0.1", 100), ("3600", 3_600_000)] {
            assert_eq!(
                config(&["--interval", value]).interval,
                Duration::from_millis(milliseconds)
            );
        }
        for value in ["0.09", "3600.1", "0", "-1", "NaN", "inf", "one", ""] {
            assert!(parse_all(&["--interval", value]).is_err(), "{value}");
        }
    }

    #[test]
    fn the_interval_goes_through_every_step_and_stops_at_the_ends() {
        let seconds = [
            0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
        ];
        let steps = seconds.map(Duration::from_secs_f64);

        for pair in steps.windows(2) {
            assert_eq!(longer(pair[0]), Some(pair[1]));
            assert_eq!(shorter(pair[1]), Some(pair[0]));
        }
        assert_eq!(shorter(steps[0]), None);
        assert_eq!(longer(steps[13]), None);
    }

    #[test]
    fn the_interval_goes_from_any_value_to_the_nearest_step() {
        for (from, down, up) in [
            (150, 100, 200),
            (2500, 2000, 5000),
            (3_599_999, 1_800_000, 3_600_000),
        ] {
            let [from, down, up] = [from, down, up].map(Duration::from_millis);

            assert_eq!(shorter(from), Some(down));
            assert_eq!(longer(from), Some(up));
        }
    }

    #[test]
    fn accepts_plain_http_urls() {
        for url in [
            "http://localhost",
            "http://localhost:8080/status",
            "http://[::1]:8080/status",
            "http://[::1]/status",
        ] {
            assert_eq!(config(&["--url", url]).url, url);
        }
    }

    #[test]
    fn rejects_bad_arguments_without_repeating_them() {
        for args in [
            &["--secret"][..],
            &["--secret=secret"],
            &["url=http://secret/"],
            &["----url=http://secret/"],
            &["--", "secret"],
            &["secret"],
            &["--help=secret"],
            &["--url"],
            &["--url="],
            &["--url", "secret"],
            &["--url", "/secret"],
            &["--url", "https://secret/"],
            &["--url", "ftp://secret/"],
            &["--url", "http://"],
            &["--url", "http:///secret"],
            &["--url", "http://:80/secret"],
            &["--url", "http://secret:99999/"],
            &["--url", "http://secret:/"],
            &["--url", "http://user:secret@localhost/"],
            &["--url", "http://secret@localhost/"],
            &["--url", "http://user:secret@localhost:8080/"],
            &["--url", "http://localhost/\u{1b}]0;secret\u{7}"],
            &["--url", "http://localhost/\u{9b}31msecret"],
            &["--url", "--interval", "2"],
            &["--log"],
            &["--log="],
            &["--log", "secret\n"],
            &["--log", "/secret\u{1b}]0;x\u{7}"],
            &["--log", "/secret\u{9b}31m"],
            &["--source"],
            &["--source", "secret"],
            &["--source", "File"],
            &["--interval"],
            &["--interval", "secret"],
            &["--sections"],
            &["--sections="],
            &["--sections", "secret"],
            &["--sections", "requests,"],
            &["--sections", "requests, secret"],
            &["--color"],
            &["--color", "secret"],
        ] {
            let error = parse_all(args).expect_err(&format!("{args:?}"));

            assert!(!error.contains("secret"), "{error}");
        }
    }
}
