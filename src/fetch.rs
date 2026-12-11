use std::{
    io::ErrorKind,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use ureq::{Agent, Error, http::StatusCode};

use crate::{
    args::{Config, Source},
    log::Log,
    metrics::Reading,
    status::Status,
};

pub const TIMEOUT: Duration = Duration::from_secs(3);

const BODY_LIMIT: u64 = 4096;
const SOURCE_DELAY: Duration = Duration::from_millis(100);

pub enum Change {
    Interval(Duration),
    Source(Source),
}

pub fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

pub fn fetch(agent: &Agent, url: &str) -> Result<Status, String> {
    let mut response = agent
        .get(url)
        .header("connection", "close")
        .call()
        .map_err(describe)?;
    if response.status() != StatusCode::OK {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_vec()
        .map_err(describe)?;
    Ok(String::from_utf8_lossy(&body).parse()?)
}

pub fn poll(config: &Config, changes: &Receiver<Change>, mut report: impl FnMut(Instant, Reading)) {
    let agent = agent(TIMEOUT);
    let open = |source| (source == Source::File).then(|| Log::new(&config.log));
    let mut log = open(config.source);
    let mut interval = config.interval;
    loop {
        let reading = match &mut log {
            Some(log) => Reading::File(log.read()),
            None => Reading::Endpoint(fetch(&agent, &config.url)),
        };
        let answered_at = Instant::now();
        report(answered_at, reading);
        let mut source_delay = None;
        while let Some(left) =
            (answered_at + source_delay.unwrap_or(interval)).checked_duration_since(Instant::now())
        {
            match changes.recv_timeout(left) {
                Ok(Change::Interval(changed)) => interval = changed,
                Ok(Change::Source(source)) => {
                    log = open(source);
                    source_delay = Some(SOURCE_DELAY);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

fn describe(error: Error) -> &'static str {
    match error {
        Error::Timeout(_) => "timed out",
        Error::HostNotFound => "host not found",
        Error::BodyExceedsLimit(_) | Error::LargeResponseHeader(..) => "response too large",
        Error::Io(error) if error.kind() == ErrorKind::ConnectionRefused => "connection refused",
        _ => "request failed",
    }
}
