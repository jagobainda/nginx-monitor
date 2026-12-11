use std::{
    env,
    fs::{self, OpenOptions},
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use nginx_monitor::{
    args::{Config, Source},
    fetch::{Change, agent, fetch, poll},
    log::Traffic,
    metrics::Reading,
    status::Status,
};

const PAGE: &str = "Active connections: 2 \n\
    server accepts handled requests\n \
    10 9 30 \n\
    Reading: 0 Writing: 1 Waiting: 1 \n";

const STATUS: Status = Status {
    active: 2,
    accepts: 10,
    handled: 9,
    requests: 30,
    reading: 0,
    writing: 1,
    waiting: 1,
};

const SHORT: Duration = Duration::from_millis(300);
const LONG: Duration = Duration::from_secs(10);
const SHORTEST: Duration = Duration::from_millis(100);

struct LogFile(PathBuf);

impl LogFile {
    fn missing(name: &str) -> Self {
        Self(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name))
    }

    fn with(name: &str, content: &str) -> Self {
        let file = Self::missing(name);
        fs::write(&file.0, content).unwrap();
        file
    }

    fn append(&self, lines: &str) {
        let mut file = OpenOptions::new().append(true).open(&self.0).unwrap();
        file.write_all(lines.as_bytes()).unwrap();
    }

    fn config(&self, url: String, source: Source, interval: Duration) -> Config {
        Config {
            log: self.0.to_str().unwrap().to_string(),
            source,
            ..endpoint(url, interval)
        }
    }
}

impl Drop for LogFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn endpoint(url: String, interval: Duration) -> Config {
    Config {
        url,
        interval,
        ..Config::default()
    }
}

fn traffic(requests: u64, connections: u64) -> Option<Result<Traffic, &'static str>> {
    Some(Ok(Traffic {
        requests,
        connections,
    }))
}

fn total(readings: &Receiver<(Instant, Reading)>, requests: u64) -> Traffic {
    let mut total = Traffic::default();
    while total.requests < requests {
        let (_, reading) = readings.recv_timeout(LONG).unwrap();
        let traffic = reading.traffic.unwrap().unwrap();
        total.requests += traffic.requests;
        total.connections += traffic.connections;
    }
    total
}

fn serve(mut handle: impl FnMut(TcpStream) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = url_of(&listener);
    thread::spawn(move || {
        for stream in listener.incoming() {
            handle(stream.unwrap());
        }
    });
    url
}

fn url_of(listener: &TcpListener) -> String {
    format!("http://{}/nginx_status", listener.local_addr().unwrap())
}

fn read_request(stream: &mut TcpStream) -> String {
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
        request.push(byte[0]);
    }
    String::from_utf8(request).unwrap()
}

fn answer(response: impl AsRef<[u8]>) -> Result<Status, String> {
    let response = response.as_ref().to_vec();
    let url = serve(move |mut stream| {
        read_request(&mut stream);
        let _ = stream.write_all(&response);
    });
    fetch(&agent(LONG), &url)
}

fn answer_repeating(start: &'static str, repeated: &'static str) -> Result<Status, String> {
    let url = serve(move |mut stream| {
        read_request(&mut stream);
        let _ = stream.write_all(start.as_bytes());
        while stream.write_all(repeated.as_bytes()).is_ok() {}
    });
    fetch(&agent(LONG), &url)
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn serve_pages() -> String {
    serve(|mut stream| {
        read_request(&mut stream);
        let _ = stream.write_all(ok(PAGE).as_bytes());
    })
}

fn polling(config: Config) -> (Sender<Change>, Receiver<(Instant, Reading)>) {
    let (change, changes) = mpsc::channel();
    let (sender, readings) = mpsc::channel();
    thread::spawn(move || {
        poll(&config, &changes, |at, reading| {
            let _ = sender.send((at, reading));
        });
    });
    (change, readings)
}

fn error(text: &str) -> Result<Status, String> {
    Err(text.to_string())
}

fn assert_times_out(url: &str) {
    let started = Instant::now();

    let result = fetch(&agent(SHORT), url);

    assert_eq!(result, error("timed out"));
    assert!(started.elapsed() < LONG);
}

#[test]
fn reads_a_page() {
    assert_eq!(answer(ok(PAGE)), Ok(STATUS));
}

#[test]
fn reads_a_page_without_length() {
    assert_eq!(answer(format!("HTTP/1.1 200 OK\r\n\r\n{PAGE}")), Ok(STATUS));
}

#[test]
fn asks_to_close_the_connection() {
    let (sender, receiver) = mpsc::channel();
    let url = serve(move |mut stream| {
        sender.send(read_request(&mut stream)).unwrap();
        stream.write_all(ok(PAGE).as_bytes()).unwrap();
    });

    fetch(&agent(LONG), &url).unwrap();

    let request = receiver.recv().unwrap().to_lowercase();
    assert!(request.starts_with("get /nginx_status http/1.1\r\n"));
    assert!(request.contains("\r\nconnection: close\r\n"));
}

#[test]
fn reports_the_http_status() {
    for code in [204, 403, 404, 500, 503] {
        let response = format!("HTTP/1.1 {code} Reason\r\ncontent-length: 0\r\n\r\n");

        assert_eq!(answer(response), error(&format!("HTTP {code}")));
    }
}

#[test]
fn does_not_follow_redirects() {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let location = url_of(&target);

    let result = answer(format!(
        "HTTP/1.1 301 Moved\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n"
    ));

    assert_eq!(result, error("HTTP 301"));
    assert!(target.accept().is_err());
}

#[test]
fn rejects_a_big_body() {
    let padded = format!("{PAGE}{}", " ".repeat(4096));

    assert_eq!(answer(ok(&padded)), error("response too large"));
}

#[test]
fn rejects_an_endless_body() {
    let result = answer_repeating("HTTP/1.1 200 OK\r\n\r\n", " ");

    assert_eq!(result, error("response too large"));
}

#[test]
fn rejects_an_endless_chunked_body() {
    let result = answer_repeating(
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
        "1\r\n \r\n",
    );

    assert_eq!(result, error("response too large"));
}

#[test]
fn rejects_endless_headers() {
    let result = answer_repeating("HTTP/1.1 200 OK\r\n", "name: value\r\n");

    assert!(result.is_err());
}

#[test]
fn times_out_without_an_answer() {
    let url = serve(|mut stream| {
        read_request(&mut stream);
        let _ = stream.read(&mut [0]);
    });

    assert_times_out(&url);
}

#[test]
fn times_out_with_a_slow_drip() {
    for start in ["HTTP/1.1 200 OK\r\n\r\n", "HTTP/1.1 200 OK\r\nname: "] {
        let url = serve(move |mut stream| {
            read_request(&mut stream);
            let _ = stream.write_all(start.as_bytes());
            while stream.write_all(b"x").is_ok() {
                thread::sleep(Duration::from_millis(20));
            }
        });

        assert_times_out(&url);
    }
}

#[test]
fn reports_a_refused_connection() {
    let result = fetch(&agent(LONG), "http://127.0.0.1:1/");

    assert_eq!(result, error("connection refused"));
}

#[test]
fn rejects_other_pages() {
    for body in [
        "",
        "<html><body>Welcome to nginx!</body></html>",
        "\x1b]0;x\x07",
        &PAGE.replace("30", "99999999999999999999"),
    ] {
        assert_eq!(answer(ok(body)), error("not a stub_status page"));
    }
    assert_eq!(
        answer(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n\xff\xfe"),
        error("not a stub_status page")
    );
}

#[test]
fn never_repeats_text_from_the_server() {
    for response in [
        "",
        "\x1b]0;x\x07",
        "HTTP/1.1 403 \x1b]0;x\x07\r\ncontent-length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\n\x1b]0;x\x07: 1\r\n\r\n",
        "HTTP/1.1 200 OK\r\ncontent-length: \x1b]0;x\x07\r\n\r\n",
        "HTTP/1.1 200 OK\r\ncontent-length: 900\r\n\r\n\x1b]0;x\x07",
        "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n\x1b]0;x\x07\r\n",
    ] {
        let error = answer(response).unwrap_err();

        assert!(
            ["request failed", "HTTP 403"].contains(&error.as_str()),
            "{error}"
        );
    }
}

#[test]
fn ignores_proxies_from_the_environment() {
    let dead = "http://127.0.0.1:1";

    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "reads_a_page"])
        .env("HTTP_PROXY", dead)
        .env("ALL_PROXY", dead)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .output()
        .unwrap();

    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 passed"), "{text}");
}

#[test]
fn polling_waits_a_whole_interval_after_a_slow_answer() {
    let interval = Duration::from_millis(100);
    let mut delay = SHORT;
    let url = serve(move |mut stream| {
        read_request(&mut stream);
        thread::sleep(delay);
        delay = Duration::ZERO;
        let _ = stream.write_all(ok(PAGE).as_bytes());
    });

    let (_change, readings) = polling(endpoint(url, interval));

    let (slow, _) = readings.recv().unwrap();
    let (next, _) = readings.recv().unwrap();
    assert!(next - slow >= interval);
}

#[test]
fn polling_survives_failures() {
    let mut answers = 0;
    let url = serve(move |mut stream| {
        read_request(&mut stream);
        answers += 1;
        let response = match answers {
            2 => "HTTP/1.1 503 Reason\r\ncontent-length: 0\r\n\r\n".to_string(),
            _ => ok(PAGE),
        };
        let _ = stream.write_all(response.as_bytes());
    });

    let (_change, readings) = polling(endpoint(url, Duration::from_millis(50)));

    let (instants, results): (Vec<_>, Vec<_>) = readings.iter().take(3).unzip();
    let expected = [Ok(STATUS), error("HTTP 503"), Ok(STATUS)].map(|status| Reading {
        status,
        traffic: None,
    });
    assert_eq!(results, expected);
    assert!(instants.is_sorted());
}

#[test]
fn a_shorter_interval_ends_a_long_wait() {
    let (change, readings) = polling(endpoint(serve_pages(), LONG));
    let (first, _) = readings.recv().unwrap();

    change.send(Change::Interval(SHORT)).unwrap();

    let (second, _) = readings.recv_timeout(LONG / 2).unwrap();
    assert!(second - first >= SHORT);
}

#[test]
fn a_longer_interval_counts_from_the_last_answer() {
    let (change, readings) = polling(endpoint(serve_pages(), SHORT));
    let (first, _) = readings.recv().unwrap();

    change.send(Change::Interval(SHORT * 3)).unwrap();

    let (second, _) = readings.recv().unwrap();
    assert!(second - first >= SHORT * 3);
}

#[test]
fn many_changes_bring_neither_bursts_nor_delays() {
    let (change, readings) = polling(endpoint(serve_pages(), LONG));
    let started = Instant::now();

    while started.elapsed() < SHORT * 5 {
        for interval in [SHORTEST * 2, SHORTEST] {
            change.send(Change::Interval(interval)).unwrap();
            thread::sleep(Duration::from_millis(2));
        }
    }

    let instants: Vec<_> = readings.try_iter().map(|(at, _)| at).collect();
    assert!(instants.len() >= 3, "{}", instants.len());
    for pair in instants.windows(2) {
        assert!(pair[1] - pair[0] >= SHORTEST);
    }
}

#[test]
fn polling_reads_the_endpoint_and_the_log() {
    let file = LogFile::with("both.log", "1.000 1\n1.000 2\n");
    let config = file.config(serve_pages(), Source::File, SHORTEST);
    let (_change, readings) = polling(config);

    let (_, first) = readings.recv().unwrap();
    file.append("1.000 2\n1.000 3\n");
    file.append("1.000 3\n1.000");
    file.append(" 4\n");
    let total = total(&readings, 4);

    assert_eq!(first.status, Ok(STATUS));
    assert_eq!(first.traffic, traffic(0, 0));
    assert_eq!(Some(Ok(total)), traffic(4, 3));
}

#[test]
fn the_log_is_read_while_the_endpoint_fails() {
    let url = serve(|mut stream| {
        read_request(&mut stream);
        let _ = stream.write_all(b"HTTP/1.1 503 Reason\r\ncontent-length: 0\r\n\r\n");
    });
    let file = LogFile::with("alone.log", "");
    let (_change, readings) = polling(file.config(url, Source::File, SHORTEST));

    let (_, first) = readings.recv().unwrap();
    file.append("1.000 1\n");

    assert_eq!(first.status, error("HTTP 503"));
    assert_eq!(first.traffic, traffic(0, 0));
    assert_eq!(total(&readings, 1).connections, 1);
}

#[test]
fn the_endpoint_is_read_while_the_log_is_missing() {
    let file = LogFile::missing("missing.log");
    let config = file.config(serve_pages(), Source::File, SHORTEST);
    let (_change, readings) = polling(config);

    for (_, reading) in readings.iter().take(2) {
        assert_eq!(reading.status, Ok(STATUS));
        assert_eq!(reading.traffic, Some(Err("log not found")));
    }
}

#[test]
fn another_source_is_read_soon_and_from_the_start() {
    let file = LogFile::with("source.log", "1.000 1\n");
    let config = file.config(serve_pages(), Source::Endpoint, LONG);
    let (change, readings) = polling(config);
    let (mut last, reading) = readings.recv().unwrap();
    assert_eq!(reading.traffic, None);

    for (source, expected) in [
        (Source::File, traffic(0, 0)),
        (Source::File, traffic(0, 0)),
        (Source::Endpoint, None),
        (Source::File, traffic(0, 0)),
    ] {
        file.append("1.000 2\n");
        change.send(Change::Source(source)).unwrap();
        change.send(Change::Interval(LONG)).unwrap();

        let (at, reading) = readings.recv_timeout(LONG / 2).unwrap();
        assert_eq!(reading.status, Ok(STATUS));
        assert_eq!(reading.traffic, expected);
        assert!(at - last >= SHORTEST);
        last = at;
    }
}

#[test]
fn after_a_change_of_source_the_interval_is_the_same() {
    let file = LogFile::with("interval.log", "");
    let config = file.config(serve_pages(), Source::Endpoint, LONG);
    let (change, readings) = polling(config);
    readings.recv().unwrap();

    change.send(Change::Source(Source::File)).unwrap();

    let (changed, _) = readings.recv_timeout(LONG / 2).unwrap();
    assert!(readings.recv_timeout(SHORT * 2).is_err());
    change.send(Change::Interval(SHORT * 3)).unwrap();
    let (next, _) = readings.recv_timeout(LONG / 2).unwrap();
    assert!(next - changed >= SHORT * 3);
}

#[test]
fn many_changes_of_source_bring_neither_bursts_nor_delays() {
    let file = LogFile::with("many.log", "");
    let config = file.config(serve_pages(), Source::Endpoint, LONG);
    let (change, readings) = polling(config);
    let started = Instant::now();

    while started.elapsed() < SHORT * 5 {
        for source in [Source::File, Source::Endpoint] {
            change.send(Change::Source(source)).unwrap();
            thread::sleep(Duration::from_millis(2));
        }
    }

    let instants: Vec<_> = readings.try_iter().map(|(at, _)| at).collect();
    assert!(instants.len() >= 3, "{}", instants.len());
    for pair in instants.windows(2) {
        assert!(pair[1] - pair[0] >= SHORTEST);
    }
}

#[test]
fn polling_ends_when_nobody_can_change_it() {
    let (change, changes) = mpsc::channel();
    drop(change);
    let mut readings = 0;

    let config = endpoint(serve_pages(), LONG);
    poll(&config, &changes, |_, _| readings += 1);

    assert_eq!(readings, 1);
}
