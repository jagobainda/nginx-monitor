use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    mem,
    path::PathBuf,
};

const LINE_LIMIT: usize = 64;
const TAIL: u64 = 4 * LINE_LIMIT as u64;
const PENDING_LIMIT: u64 = 64 * 1024 * 1024;
const SEEN_LIMIT: usize = 65_536;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub requests: u64,
    pub connections: u64,
    pub finished: u64,
    pub in_progress: Option<u64>,
}

pub struct Log {
    path: PathBuf,
    cursor: Option<Cursor>,
    unreported: Traffic,
    seen: Seen,
}

impl Log {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            cursor: None,
            unreported: Traffic::default(),
            seen: Seen::default(),
        }
    }

    pub fn read(&mut self) -> Result<Traffic, &'static str> {
        let metadata = fs::metadata(&self.path).map_err(describe)?;
        if !metadata.is_file() {
            return Err("log is not a file");
        }
        let len = metadata.len();
        let file = File::open(&self.path).map_err(describe)?;

        let Some(cursor) = &mut self.cursor else {
            let mut cursor = Cursor::near_end(len);
            cursor.advance(&file, len, |_| {})?;
            self.cursor = Some(cursor);
            return Ok(Traffic::default());
        };
        if len < cursor.position {
            *cursor = Cursor::near_end(0);
        }
        if len - cursor.position > PENDING_LIMIT {
            *cursor = Cursor::near_end(len);
            cursor.advance(&file, len, |_| {}).ok();
            return Err("log grew too fast");
        }
        cursor.advance(&file, len, |connection| {
            self.unreported.requests += 1;
            self.unreported.connections += u64::from(self.seen.insert(connection));
        })?;
        Ok(mem::take(&mut self.unreported))
    }
}

struct Cursor {
    position: u64,
    inside_line: bool,
    valid: bool,
}

impl Cursor {
    fn near_end(len: u64) -> Self {
        let position = len.saturating_sub(TAIL);
        Self {
            position,
            inside_line: position > 0,
            valid: true,
        }
    }

    fn advance(
        &mut self,
        file: &File,
        len: u64,
        mut count: impl FnMut(u64),
    ) -> Result<(), &'static str> {
        let mut reader = BufReader::new(file);
        reader
            .seek(SeekFrom::Start(self.position))
            .map_err(describe)?;
        let mut reader = reader.take(len - self.position);
        let mut line = Vec::with_capacity(LINE_LIMIT);
        loop {
            line.clear();
            reader
                .by_ref()
                .take(LINE_LIMIT as u64)
                .read_until(b'\n', &mut line)
                .map_err(describe)?;
            let complete = line.ends_with(b"\n");
            if !complete && line.len() < LINE_LIMIT {
                break;
            }

            let connection = parse(&line).filter(|_| !self.inside_line);
            if let Some(connection) = connection {
                count(connection);
            }
            self.position += line.len() as u64;
            self.inside_line = !complete;
            self.valid = connection.is_some();
        }
        if self.valid {
            Ok(())
        } else {
            Err("log has another format")
        }
    }
}

#[derive(Default)]
struct Seen {
    connections: HashSet<u64>,
    order: VecDeque<u64>,
}

impl Seen {
    fn insert(&mut self, connection: u64) -> bool {
        let new = self.connections.insert(connection);
        if new {
            self.order.push_back(connection);
        }
        if self.order.len() > SEEN_LIMIT
            && let Some(oldest) = self.order.pop_front()
        {
            self.connections.remove(&oldest);
        }
        new
    }
}

fn parse(line: &[u8]) -> Option<u64> {
    let line = str::from_utf8(line).ok()?.strip_suffix('\n')?;
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (time, connection) = line.split_once(' ')?;
    let (seconds, milliseconds) = time.split_once('.')?;
    number(seconds)?;
    number(milliseconds)?;
    number(connection)
}

fn number(text: &str) -> Option<u64> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn describe(error: io::Error) -> &'static str {
    match error.kind() {
        ErrorKind::NotFound => "log not found",
        ErrorKind::PermissionDenied => "log permission denied",
        _ => "log not readable",
    }
}

#[cfg(test)]
mod tests {
    use std::{
        env,
        fs::OpenOptions,
        io::Write,
        process,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    const BAD_FORMAT: Result<Traffic, &str> = Err("log has another format");

    struct Fixture {
        path: PathBuf,
        log: Log,
    }

    impl Fixture {
        fn missing() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = env::temp_dir().join(format!(
                "nginx-monitor-log-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            Self {
                log: Log::new(&path),
                path,
            }
        }

        fn with(content: impl AsRef<[u8]>) -> Self {
            let fixture = Self::missing();
            fixture.replace(content);
            fixture
        }

        fn started() -> Self {
            let mut fixture = Self::with("");
            assert_eq!(fixture.log.read(), traffic(0, 0));
            fixture
        }

        fn replace(&self, content: impl AsRef<[u8]>) {
            fs::write(&self.path, content).unwrap();
        }

        fn append(&self, content: impl AsRef<[u8]>) {
            let mut file = OpenOptions::new().append(true).open(&self.path).unwrap();
            file.write_all(content.as_ref()).unwrap();
        }

        fn resize(&self, len: u64) {
            let file = OpenOptions::new().write(true).open(&self.path).unwrap();
            file.set_len(len).unwrap();
        }

        fn append_and_read(&mut self, content: impl AsRef<[u8]>) -> Result<Traffic, &'static str> {
            self.append(content);
            self.log.read()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            let _ = fs::remove_dir(&self.path);
        }
    }

    fn traffic(requests: u64, connections: u64) -> Result<Traffic, &'static str> {
        Ok(Traffic {
            requests,
            connections,
            ..Traffic::default()
        })
    }

    fn lines(connections: impl IntoIterator<Item = u64>) -> String {
        connections
            .into_iter()
            .map(|connection| format!("1718000000.123 {connection}\n"))
            .collect()
    }

    #[test]
    fn counts_requests_and_distinct_connections_across_readings() {
        let mut fixture = Fixture::started();

        assert_eq!(fixture.append_and_read(lines([1, 2, 2, 3])), traffic(4, 3));
        assert_eq!(fixture.log.read(), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([3, 4, 1])), traffic(3, 1));
        assert_eq!(
            fixture.append_and_read(lines(0..10_000)),
            traffic(10_000, 9_996)
        );
    }

    #[test]
    fn ignores_what_was_already_written() {
        for existing in [1, 2, 10, 1000] {
            let mut fixture = Fixture::with(lines(0..existing));

            assert_eq!(fixture.log.read(), traffic(0, 0));
            assert_eq!(
                fixture.append_and_read(lines([0, 0, existing])),
                traffic(3, 2)
            );
        }
    }

    #[test]
    fn starts_whatever_the_alignment_of_the_tail() {
        for length in 1..=20 {
            let connection = "1".repeat(length);
            let mut fixture = Fixture::with(format!("1.000 {connection}\n").repeat(100));

            assert_eq!(fixture.log.read(), traffic(0, 0), "{length}");
            assert_eq!(
                fixture.append_and_read(lines([7])),
                traffic(1, 1),
                "{length}"
            );
        }
    }

    #[test]
    fn waits_for_the_end_of_a_line() {
        for existing in ["", &lines([9]), &lines(0..100)] {
            let mut fixture = Fixture::with(format!("{existing}1718000000.1"));

            assert_eq!(fixture.log.read(), traffic(0, 0));
            assert_eq!(fixture.append_and_read("23 12"), traffic(0, 0));
            assert_eq!(
                fixture.append_and_read("3\n1718000000.124 12"),
                traffic(1, 1)
            );
            assert_eq!(fixture.append_and_read("3\r"), traffic(0, 0));
            assert_eq!(fixture.append_and_read("\n"), traffic(1, 0));
        }
    }

    #[test]
    fn reads_a_rotated_or_truncated_file_from_its_beginning() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read(lines(0..5)), traffic(5, 5));

        fixture.replace(lines([4, 5]));
        assert_eq!(fixture.log.read(), traffic(2, 1));

        fixture.replace("");
        assert_eq!(fixture.log.read(), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([6])), traffic(1, 1));
    }

    #[test]
    fn rotation_forgets_an_unfinished_line() {
        for unfinished in ["1718000000.1".to_string(), "x".repeat(100)] {
            let mut fixture = Fixture::started();
            fixture.append_and_read(lines(0..5)).unwrap();
            let _ = fixture.append_and_read(unfinished);

            fixture.replace(lines([6, 7]));

            assert_eq!(fixture.log.read(), traffic(2, 2));
        }
    }

    #[test]
    fn counts_what_was_logged_while_the_file_was_missing() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read(lines(0..5)), traffic(5, 5));

        fs::remove_file(&fixture.path).unwrap();
        assert_eq!(fixture.log.read(), Err("log not found"));
        assert_eq!(fixture.log.read(), Err("log not found"));

        fixture.replace(lines([5, 6]));
        assert_eq!(fixture.log.read(), traffic(2, 2));
    }

    #[test]
    fn starts_at_the_end_of_a_file_that_appears_later() {
        let mut fixture = Fixture::missing();
        assert_eq!(fixture.log.read(), Err("log not found"));

        fixture.replace(lines(0..5));

        assert_eq!(fixture.log.read(), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([5])), traffic(1, 1));
    }

    #[test]
    fn rejects_a_directory() {
        let mut fixture = Fixture::missing();
        fs::create_dir(&fixture.path).unwrap();

        assert_eq!(fixture.log.read(), Err("log is not a file"));
    }

    #[test]
    fn rejects_another_format() {
        for line in [
            &b"\n"[..],
            b"\r\n",
            b" \n",
            b"1.000\n",
            b"1.000 \n",
            b" 1\n",
            b"1 1\n",
            b". 1\n",
            b"1. 1\n",
            b".5 1\n",
            b"1.0.0 1\n",
            b"-1.000 1\n",
            b"1.000 -1\n",
            b"1.000 +1\n",
            b"+1.000 1\n",
            b"1.000 1.5\n",
            b"1.000  1\n",
            b" 1.000 1\n",
            b"1.000 1 \n",
            b"1.000 1 secret\n",
            b"1.000\t1\n",
            b"1.000 1\r\r\n",
            b"1.000 1\x1b[31m\n",
            b"1.000 1\0\n",
            b"1.000 \xff\n",
            b"1.000 18446744073709551616\n",
            b"18446744073709551616.000 1\n",
            b"127.0.0.1 - - [secret] \"GET /secret HTTP/1.1\" 200\n",
        ] {
            let text = line.escape_ascii();
            let mut starting = Fixture::with(line);
            let mut running = Fixture::started();

            assert_eq!(starting.log.read(), BAD_FORMAT, "{text}");
            assert_eq!(running.append_and_read(line), BAD_FORMAT, "{text}");
            assert_eq!(running.log.read(), BAD_FORMAT, "{text}");
        }
    }

    #[test]
    fn accepts_the_largest_connection() {
        let mut fixture = Fixture::started();

        assert_eq!(fixture.append_and_read(lines([u64::MAX])), traffic(1, 1));
    }

    #[test]
    fn recovers_when_good_lines_come() {
        let mut fixture = Fixture::with("secret\n");
        assert_eq!(fixture.log.read(), BAD_FORMAT);

        assert_eq!(fixture.append_and_read(lines([1])), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([2])), traffic(1, 1));
    }

    #[test]
    fn recovers_when_the_file_is_emptied() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read("secret\n"), BAD_FORMAT);

        fixture.replace("");

        assert_eq!(fixture.log.read(), traffic(0, 0));
    }

    #[test]
    fn a_failed_reading_loses_nothing() {
        let mut fixture = Fixture::started();

        assert_eq!(
            fixture.append_and_read(lines([1, 2, 2]) + "secret\n"),
            BAD_FORMAT
        );
        assert_eq!(fixture.append_and_read("secret\n"), BAD_FORMAT);
        assert_eq!(fixture.append_and_read(lines([2, 3])), traffic(5, 3));
        assert_eq!(fixture.log.read(), traffic(0, 0));
    }

    #[test]
    fn does_not_count_garbage_in_the_middle() {
        let mut fixture = Fixture::started();

        let content = lines([1]) + "\nsecret\n\0\n" + &lines([2, 1]);

        assert_eq!(fixture.append_and_read(content), traffic(3, 2));
    }

    #[test]
    fn does_not_count_the_rest_of_a_long_line() {
        for length in 50..150 {
            let long = "x".repeat(length);
            let mut fixture = Fixture::started();

            assert_eq!(
                fixture.append_and_read(format!("{long}{}", lines([1]))),
                BAD_FORMAT,
                "{length}"
            );
            assert_eq!(fixture.append_and_read(&long), BAD_FORMAT, "{length}");
            assert_eq!(fixture.append_and_read(lines([1])), BAD_FORMAT, "{length}");
            assert_eq!(
                fixture.append_and_read(lines([2])),
                traffic(1, 1),
                "{length}"
            );
        }
    }

    #[test]
    fn limits_the_length_of_a_line() {
        for (zeros, expected) in [(42, traffic(1, 1)), (43, BAD_FORMAT)] {
            let mut fixture = Fixture::started();
            let line = format!("1718000000.123 {}123456\n", "0".repeat(zeros));

            assert_eq!(fixture.append_and_read(line), expected);
        }
    }

    #[test]
    fn survives_a_huge_file_without_newlines() {
        let content = "x".repeat(4 * 1024 * 1024);
        let mut starting = Fixture::with(&content);
        let mut running = Fixture::started();

        assert_eq!(starting.log.read(), BAD_FORMAT);
        assert_eq!(running.append_and_read(&content), BAD_FORMAT);
        assert_eq!(
            running.append_and_read("\n".to_string() + &lines([1])),
            traffic(1, 1)
        );
    }

    #[test]
    fn skips_to_the_end_when_too_much_is_pending() {
        let mut fixture = Fixture::started();
        fixture.resize(PENDING_LIMIT + 1);

        assert_eq!(fixture.log.read(), Err("log grew too fast"));
        assert_eq!(fixture.log.read(), BAD_FORMAT);
        assert_eq!(
            fixture.append_and_read("\n".to_string() + &lines([1, 2])),
            traffic(2, 2)
        );
    }

    #[test]
    fn counts_only_what_follows_the_skipped_lines() {
        let mut fixture = Fixture::started();
        fixture.resize(PENDING_LIMIT);
        fixture.append("\n".to_string() + &lines(0..100));

        assert_eq!(fixture.log.read(), Err("log grew too fast"));
        assert_eq!(fixture.append_and_read(lines([99, 100])), traffic(2, 2));
    }

    #[test]
    fn remembers_a_limited_number_of_connections() {
        let limit = SEEN_LIMIT as u64;
        let mut fixture = Fixture::started();

        assert_eq!(
            fixture.append_and_read(lines(0..=limit)),
            traffic(limit + 1, limit + 1)
        );
        assert_eq!(fixture.append_and_read(lines([limit, 1])), traffic(2, 0));
        assert_eq!(fixture.append_and_read(lines([0])), traffic(1, 1));
        assert_eq!(fixture.append_and_read(lines([1])), traffic(1, 1));
        assert_eq!(fixture.log.seen.connections.len(), SEEN_LIMIT);
        assert_eq!(fixture.log.seen.order.len(), SEEN_LIMIT);
    }
}
