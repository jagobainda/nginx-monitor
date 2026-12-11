use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    mem,
    path::{Path, PathBuf},
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

const LINE_LIMIT: usize = 128;
const TAIL: u64 = 4 * 1024 * 1024;
const PENDING_LIMIT: u64 = 64 * 1024 * 1024;
const SEEN_LIMIT: usize = 65_536;
const IN_PROGRESS_LIMIT: usize = 65_536;
const DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub requests: u64,
    pub connections: u64,
    pub finished: u64,
    pub in_progress: Option<u64>,
}

pub struct Log {
    path: PathBuf,
    proc: PathBuf,
    cursor: Option<Cursor>,
    tally: Tally,
}

impl Log {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            proc: "/proc".into(),
            cursor: None,
            tally: Tally::default(),
        }
    }

    pub fn read(&mut self) -> Result<Traffic, &'static str> {
        let metadata = fs::metadata(&self.path).map_err(describe)?;
        if !metadata.is_file() {
            return Err("log is not a file");
        }
        let file = File::open(&self.path).map_err(describe)?;
        let len = file.metadata().map_err(describe)?.len();

        let Some(cursor) = &mut self.cursor else {
            let mut cursor = Cursor::new(file);
            cursor.read_tail(len, &mut self.tally).map_err(describe)?;
            self.cursor.insert(cursor).check_format()?;
            return Ok(self.tally.report(&self.proc));
        };
        let pending = match cursor.pending_in(&file).map_err(describe)? {
            Some(pending) => {
                cursor.file = file;
                pending
            }
            None => {
                if let Ok(Some(rest @ ..=PENDING_LIMIT)) = cursor.pending_in(&cursor.file) {
                    cursor.advance(rest, |entry| self.tally.count(&entry)).ok();
                }
                if len == 0 {
                    return Ok(self.tally.report(&self.proc));
                }
                *cursor = Cursor::new(file);
                len
            }
        };
        if pending > PENDING_LIMIT {
            self.tally.in_progress.clear();
            cursor.read_tail(len, &mut self.tally).ok();
            return Err("log grew too fast");
        }
        cursor
            .advance(pending, |entry| self.tally.count(&entry))
            .map_err(describe)?;
        cursor.check_format()?;
        Ok(self.tally.report(&self.proc))
    }
}

struct Cursor {
    file: File,
    position: u64,
    last_read: Vec<u8>,
    inside_line: bool,
    valid: bool,
}

impl Cursor {
    fn new(file: File) -> Self {
        Self {
            file,
            position: 0,
            last_read: Vec::new(),
            inside_line: false,
            valid: true,
        }
    }

    fn pending_in(&self, mut file: &File) -> io::Result<Option<u64>> {
        let Some(pending) = file.metadata()?.len().checked_sub(self.position) else {
            return Ok(None);
        };
        let mut bytes = vec![0; self.last_read.len()];
        file.seek(SeekFrom::Start(self.position - bytes.len() as u64))?;
        match file.read_exact(&mut bytes) {
            Ok(()) => Ok((bytes == self.last_read).then_some(pending)),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read_tail(&mut self, len: u64, tally: &mut Tally) -> io::Result<()> {
        self.position = len.saturating_sub(TAIL);
        self.inside_line = self.position > 0;
        self.advance(len - self.position, |entry| {
            tally.track(&entry);
        })
    }

    fn advance(&mut self, pending: u64, mut count: impl FnMut(Entry)) -> io::Result<()> {
        let mut reader = BufReader::new(&self.file);
        reader.seek(SeekFrom::Start(self.position))?;
        let mut reader = reader.take(pending);
        let mut line = Vec::with_capacity(LINE_LIMIT);
        loop {
            line.clear();
            reader
                .by_ref()
                .take(LINE_LIMIT as u64)
                .read_until(b'\n', &mut line)?;
            let complete = line.ends_with(b"\n");
            if !complete && line.len() < LINE_LIMIT {
                return Ok(());
            }

            let entry = Entry::parse(&line).filter(|_| !self.inside_line);
            self.position += line.len() as u64;
            self.inside_line = !complete;
            self.valid = entry.is_some();
            if let Some(entry) = entry {
                count(entry);
            }
            mem::swap(&mut self.last_read, &mut line);
        }
    }

    fn check_format(&self) -> Result<(), &'static str> {
        if self.valid {
            Ok(())
        } else {
            Err("log has another format")
        }
    }
}

#[derive(Default)]
struct Tally {
    unreported: Traffic,
    seen: Seen,
    in_progress: HashMap<u128, Request>,
    counts_at_end: bool,
}

struct Request {
    seconds: u64,
    pid: u32,
}

impl Tally {
    fn track(&mut self, entry: &Entry) -> bool {
        self.counts_at_end = matches!(entry.event, Event::Request);
        match entry.event {
            Event::Request => true,
            Event::Start { id, pid } => {
                let new = !self.in_progress.contains_key(&id);
                if new && self.in_progress.len() < IN_PROGRESS_LIMIT {
                    let request = Request {
                        seconds: entry.seconds,
                        pid,
                    };
                    self.in_progress.insert(id, request);
                }
                new
            }
            Event::End { id } => self.in_progress.remove(&id).is_some(),
        }
    }

    fn count(&mut self, entry: &Entry) {
        if !self.track(entry) {
            return;
        }
        if matches!(entry.event, Event::End { .. }) {
            self.unreported.finished += 1;
        } else {
            self.unreported.requests += 1;
            self.unreported.connections += u64::from(self.seen.insert(entry.connection));
        }
    }

    fn report(&mut self, proc: &Path) -> Traffic {
        self.forget_lost(proc);
        Traffic {
            in_progress: (!self.counts_at_end).then_some(self.in_progress.len() as u64),
            ..mem::take(&mut self.unreported)
        }
    }

    fn forget_lost(&mut self, proc: &Path) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.in_progress
            .retain(|_, request| now.abs_diff(request.seconds) <= DAY);

        if fs::read(proc.join("1/comm")).is_err() {
            return;
        }
        let mut alive = HashMap::new();
        self.in_progress.retain(|_, Request { pid, .. }| {
            *alive
                .entry(*pid)
                .or_insert_with(|| is_alive(&proc.join(format!("{pid}/comm"))))
        });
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

struct Entry {
    seconds: u64,
    connection: u64,
    event: Event,
}

enum Event {
    Request,
    Start { id: u128, pid: u32 },
    End { id: u128 },
}

impl Entry {
    fn parse(line: &[u8]) -> Option<Self> {
        let line = str::from_utf8(line).ok()?.strip_suffix('\n')?;
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut fields = line.split(' ');
        let (seconds, milliseconds) = fields.next()?.split_once('.')?;
        number::<u64>(milliseconds)?;
        let entry = Self {
            seconds: number(seconds)?,
            connection: number(fields.next()?)?,
            event: match fields.next() {
                None => Event::Request,
                Some(sign) => Event::parse(sign, fields.next()?, fields.next()?)?,
            },
        };
        fields.next().is_none().then_some(entry)
    }
}

impl Event {
    fn parse(sign: &str, id: &str, pid: &str) -> Option<Self> {
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let id = u128::from_str_radix(id, 16).ok()?;
        let pid = number(pid)?;
        match sign {
            "+" => Some(Self::Start { id, pid }),
            "-" => Some(Self::End { id }),
            _ => None,
        }
    }
}

fn number<T: FromStr>(text: &str) -> Option<T> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn is_alive(comm: &Path) -> bool {
    match fs::read(comm) {
        Ok(name) => name.starts_with(b"nginx"),
        Err(error) => error.kind() != ErrorKind::NotFound,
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

    const BAD_FORMAT: Counted = Err("log has another format");
    const WORKER: u32 = 7;

    type Counted = Result<(u64, u64), &'static str>;

    struct Fixture {
        directory: PathBuf,
        path: PathBuf,
        log: Log,
    }

    impl Fixture {
        fn missing() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let directory = env::temp_dir().join(format!(
                "nginx-monitor-log-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            let path = directory.join("log");
            let mut log = Log::new(&path);
            log.proc = directory.join("proc");
            Self {
                directory,
                path,
                log,
            }
        }

        fn with(content: impl AsRef<[u8]>) -> Self {
            let fixture = Self::missing();
            fixture.replace(content);
            fixture
        }

        fn started() -> Self {
            let mut fixture = Self::with("");
            assert_eq!(fixture.read(), traffic(0, 0));
            fixture
        }

        fn replace(&self, content: impl AsRef<[u8]>) {
            fs::write(&self.path, content).unwrap();
        }

        fn append(&self, content: impl AsRef<[u8]>) {
            append(&self.path, content);
        }

        fn resize(&self, len: u64) {
            let file = OpenOptions::new().write(true).open(&self.path).unwrap();
            file.set_len(len).unwrap();
        }

        fn rotated(&self, name: &str) -> PathBuf {
            self.directory.join(name)
        }

        fn rotate(&self, name: &str) {
            fs::rename(&self.path, self.rotated(name)).unwrap();
        }

        fn append_to_rotated(&self, name: &str, content: impl AsRef<[u8]>) {
            append(&self.rotated(name), content);
        }

        fn read(&mut self) -> Counted {
            let traffic = self.log.read()?;
            Ok((traffic.requests, traffic.connections))
        }

        fn append_and_read(&mut self, content: impl AsRef<[u8]>) -> Counted {
            self.append(content);
            self.read()
        }

        fn append_and_read_all(&mut self, content: impl AsRef<[u8]>) -> Traffic {
            self.append(content);
            self.log.read().unwrap()
        }

        fn set_process(&self, pid: u32, name: &str) {
            let directory = self.log.proc.join(pid.to_string());
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("comm"), name).unwrap();
        }

        fn end_process(&self, pid: u32) {
            fs::remove_dir_all(self.log.proc.join(pid.to_string())).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    fn append(path: &Path, content: impl AsRef<[u8]>) {
        let mut file = OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(content.as_ref()).unwrap();
    }

    fn traffic(requests: u64, connections: u64) -> Counted {
        Ok((requests, connections))
    }

    fn all(requests: u64, connections: u64, finished: u64, in_progress: u64) -> Traffic {
        Traffic {
            in_progress: Some(in_progress),
            ..at_end(requests, connections, finished)
        }
    }

    fn at_end(requests: u64, connections: u64, finished: u64) -> Traffic {
        Traffic {
            requests,
            connections,
            finished,
            in_progress: None,
        }
    }

    fn now() -> u64 {
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        elapsed.as_secs()
    }

    fn event(seconds: u64, sign: char, id: u64, pid: u32) -> String {
        let connection = id / 2;
        format!("{seconds}.123 {connection} {sign} {id:032x} {pid}\n")
    }

    fn starts(ids: impl IntoIterator<Item = u64>) -> String {
        let now = now();
        ids.into_iter()
            .map(|id| event(now, '+', id, WORKER))
            .collect()
    }

    fn ends(ids: impl IntoIterator<Item = u64>) -> String {
        let now = now();
        ids.into_iter()
            .map(|id| event(now, '-', id, WORKER))
            .collect()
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
        assert_eq!(fixture.read(), traffic(0, 0));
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

            assert_eq!(fixture.read(), traffic(0, 0));
            assert_eq!(
                fixture.append_and_read(lines([0, 0, existing])),
                traffic(3, 2)
            );
        }
    }

    #[test]
    fn waits_for_the_end_of_a_line() {
        for existing in ["", &lines([9]), &lines(0..100)] {
            let mut fixture = Fixture::with(format!("{existing}1718000000.1"));

            assert_eq!(fixture.read(), traffic(0, 0));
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
        assert_eq!(fixture.read(), traffic(2, 1));

        fixture.replace("");
        assert_eq!(fixture.read(), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([6])), traffic(1, 1));
    }

    #[test]
    fn rotation_forgets_an_unfinished_line() {
        for unfinished in ["1718000000.1".to_string(), "x".repeat(100)] {
            let mut fixture = Fixture::started();
            fixture.append_and_read(lines(0..5)).unwrap();
            let _ = fixture.append_and_read(unfinished);

            fixture.replace(lines([6, 7]));

            assert_eq!(fixture.read(), traffic(2, 2));
        }
    }

    #[test]
    fn counts_what_was_logged_while_the_file_was_missing() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read(lines(0..5)), traffic(5, 5));

        fs::remove_file(&fixture.path).unwrap();
        assert_eq!(fixture.read(), Err("log not found"));
        assert_eq!(fixture.read(), Err("log not found"));

        fixture.replace(lines([5, 6]));
        assert_eq!(fixture.read(), traffic(2, 2));
    }

    #[test]
    fn starts_at_the_end_of_a_file_that_appears_later() {
        let mut fixture = Fixture::missing();
        assert_eq!(fixture.read(), Err("log not found"));

        fixture.replace(lines(0..5));

        assert_eq!(fixture.read(), traffic(0, 0));
        assert_eq!(fixture.append_and_read(lines([5])), traffic(1, 1));
    }

    #[test]
    fn rejects_a_directory() {
        let mut fixture = Fixture::missing();
        fs::create_dir(&fixture.path).unwrap();

        assert_eq!(fixture.read(), Err("log is not a file"));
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

            assert_eq!(starting.read(), BAD_FORMAT, "{text}");
            assert_eq!(running.append_and_read(line), BAD_FORMAT, "{text}");
            assert_eq!(running.read(), BAD_FORMAT, "{text}");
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
        assert_eq!(fixture.read(), BAD_FORMAT);

        assert_eq!(fixture.append_and_read(lines([1])), traffic(1, 1));
        assert_eq!(fixture.append_and_read(lines([1, 2])), traffic(2, 1));
    }

    #[test]
    fn recovers_when_the_file_is_emptied() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read("secret\n"), BAD_FORMAT);

        fixture.replace("");

        assert_eq!(fixture.read(), traffic(0, 0));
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
        assert_eq!(fixture.read(), traffic(0, 0));
    }

    #[test]
    fn does_not_count_garbage_in_the_middle() {
        let mut fixture = Fixture::started();

        let content = lines([1]) + "\nsecret\n\0\n" + &lines([2, 1]);

        assert_eq!(fixture.append_and_read(content), traffic(3, 2));
    }

    #[test]
    fn does_not_count_the_rest_of_a_long_line() {
        for length in LINE_LIMIT - 30..LINE_LIMIT + 60 {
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
        for (zeros, expected) in [(106, traffic(1, 1)), (107, BAD_FORMAT)] {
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

        assert_eq!(starting.read(), BAD_FORMAT);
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

        assert_eq!(fixture.read(), Err("log grew too fast"));
        assert_eq!(fixture.read(), BAD_FORMAT);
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

        assert_eq!(fixture.read(), Err("log grew too fast"));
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
        assert_eq!(fixture.log.tally.seen.connections.len(), SEEN_LIMIT);
        assert_eq!(fixture.log.tally.seen.order.len(), SEEN_LIMIT);
    }

    #[test]
    fn counts_what_is_in_progress() {
        let mut fixture = Fixture::started();

        for (content, expected) in [
            (starts(0..6), all(6, 3, 0, 6)),
            (ends([1, 4]), all(0, 0, 2, 4)),
            (ends([0]) + &starts([6, 7]) + &ends([6]), all(2, 1, 2, 4)),
            (String::new(), all(0, 0, 0, 4)),
            (starts([8]) + &ends([2, 3, 5, 7]), all(1, 1, 4, 1)),
            (ends([8]), all(0, 0, 1, 0)),
        ] {
            assert_eq!(fixture.append_and_read_all(&content), expected, "{content}");
        }
    }

    #[test]
    fn counts_a_request_once() {
        let mut fixture = Fixture::started();

        for (content, expected) in [
            (starts([1, 1, 2]), all(2, 2, 0, 2)),
            (starts([1]), all(0, 0, 0, 2)),
            (ends([1, 1]), all(0, 0, 1, 1)),
            (ends([1, 9]), all(0, 0, 0, 1)),
            (starts([1]), all(1, 0, 0, 2)),
            (ends([2, 1]), all(0, 0, 2, 0)),
        ] {
            assert_eq!(fixture.append_and_read_all(&content), expected, "{content}");
        }
    }

    #[test]
    fn waits_for_the_end_of_a_start_and_of_an_end() {
        let start = starts([1]);
        let end = ends([1]);
        for cut in 0..start.len() {
            let mut fixture = Fixture::started();

            assert_eq!(fixture.append_and_read_all(&start[..cut]), all(0, 0, 0, 0));
            assert_eq!(fixture.append_and_read_all(&start[cut..]), all(1, 1, 0, 1));
            assert_eq!(fixture.append_and_read_all(&end[..cut]), all(0, 0, 0, 1));
            assert_eq!(fixture.append_and_read_all(&end[cut..]), all(0, 0, 1, 0));
        }
    }

    #[test]
    fn finds_what_started_before_the_first_reading() {
        let mut fixture = Fixture::with(starts(0..5) + &ends([1, 9]));

        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 4)));
        assert_eq!(fixture.append_and_read_all(starts([0])), all(0, 0, 0, 4));
        assert_eq!(
            fixture.append_and_read_all(ends([0, 1]) + &starts([1])),
            all(1, 1, 1, 4)
        );
    }

    #[test]
    fn does_not_know_what_started_before_the_tail() {
        let filler = TAIL as usize / starts([0]).len() - 1;
        for (filler, expected) in [(filler, all(0, 0, 0, 1)), (filler + 1, all(0, 0, 0, 0))] {
            let mut fixture = Fixture::with(starts([1]) + &ends([9]).repeat(filler));

            assert_eq!(fixture.log.read(), Ok(expected));
            assert_eq!(
                fixture.append_and_read_all(ends([1])),
                all(0, 0, expected.in_progress.unwrap(), 0)
            );
        }
    }

    #[test]
    fn finds_what_is_in_progress_whatever_the_alignment_of_the_tail() {
        let line = ends([9]);
        let lines = line.repeat(TAIL as usize / line.len() + 2);
        for cut in (0..line.len()).step_by(13) {
            let mut fixture = Fixture::with(lines[cut..].to_string() + &starts([1, 2]));

            assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 2)), "{cut}");
        }
    }

    #[test]
    fn follows_a_renamed_file_until_the_new_one_has_something() {
        for id in [0, 100] {
            let mut fixture = Fixture::started();
            fixture.append(starts(0..4));
            assert_eq!(fixture.log.read(), Ok(all(4, 2, 0, 4)));

            fixture.append(ends([0]));
            fixture.rotate("log.1");
            assert_eq!(fixture.log.read(), Err("log not found"));
            fixture.append_to_rotated("log.1", ends([1]));
            fixture.replace("");
            assert_eq!(fixture.log.read(), Ok(all(0, 0, 2, 2)));
            fixture.append_to_rotated("log.1", starts([4]));
            assert_eq!(fixture.log.read(), Ok(all(1, 1, 0, 3)));
            assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 3)));

            fixture.append_to_rotated("log.1", ends([4]));
            fixture.append(starts(id + 5..id + 20) + &ends([2]));
            assert_eq!(fixture.log.read().unwrap().finished, 2);
            assert_eq!(fixture.append_and_read_all(ends([3, 4])).finished, 1);
            assert_eq!(fixture.log.read().unwrap().in_progress, Some(15));
        }
    }

    #[test]
    fn keeps_what_is_in_progress_after_two_rotations() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts(0..4)), all(4, 2, 0, 4));

        for (name, id, expected) in [("log.1", 0, all(1, 1, 1, 4)), ("log.2", 1, all(1, 0, 1, 4))] {
            fixture.rotate(name);
            fixture.replace(starts([id + 4]) + &ends([id]));
            assert_eq!(fixture.log.read(), Ok(expected), "{name}");
        }

        fixture.rotate("log.3");
        fixture.replace("");
        fixture.rotate("log.4");
        fixture.replace(ends([2, 3, 4, 5]));
        assert_eq!(fixture.log.read(), Ok(all(0, 0, 4, 0)));
    }

    #[test]
    fn ignores_the_errors_of_a_renamed_file() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts([1])), all(1, 1, 0, 1));

        fixture.append("secret\n");
        fixture.rotate("log.1");
        fixture.replace("");

        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 1)));
        assert_eq!(fixture.append_and_read_all(ends([1])), all(0, 0, 1, 0));
    }

    #[test]
    fn does_not_read_too_much_of_a_renamed_file() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts([1])), all(1, 1, 0, 1));

        fixture.append(ends([1]));
        fixture.resize(PENDING_LIMIT + 1024);
        fixture.rotate("log.1");
        fixture.replace("");

        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 1)));
        assert_eq!(fixture.append_and_read_all(starts([2])), all(1, 1, 0, 2));
    }

    #[test]
    fn recognizes_another_file_larger_than_the_position() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts([1, 2])), all(2, 2, 0, 2));

        fixture.rotate("log.1");
        fixture.replace(starts([3, 4, 5]) + &ends([1]));
        assert_eq!(fixture.log.read(), Ok(all(3, 1, 1, 4)));

        fixture.replace(ends([2, 3]) + &starts(6..12));
        assert_eq!(fixture.log.read(), Ok(all(6, 3, 2, 8)));
    }

    #[test]
    fn follows_a_file_that_replaces_an_empty_one() {
        let mut fixture = Fixture::started();

        fixture.rotate("log.1");
        fixture.replace(starts([1]));
        assert_eq!(fixture.log.read(), Ok(all(1, 1, 0, 1)));

        assert_eq!(fixture.append_and_read_all(ends([1])), all(0, 0, 1, 0));
    }

    #[test]
    fn reads_the_rest_of_a_deleted_file() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts([1, 2])), all(2, 2, 0, 2));

        fixture.append(ends([1]));
        fs::remove_file(&fixture.path).unwrap();
        assert_eq!(fixture.log.read(), Err("log not found"));
        fixture.replace(starts([3]));

        assert_eq!(fixture.log.read(), Ok(all(1, 0, 1, 2)));
    }

    #[test]
    fn keeps_what_is_in_progress_when_the_file_is_copied_and_truncated() {
        for id in [10, 20] {
            let mut fixture = Fixture::started();
            assert_eq!(fixture.append_and_read_all(starts(0..4)), all(4, 2, 0, 4));

            fs::copy(&fixture.path, fixture.rotated("log.1")).unwrap();
            fixture.resize(0);
            fixture.append(ends([0]) + &starts(10..id));

            assert_eq!(
                fixture.log.read(),
                Ok(all(id - 10, (id - 10) / 2, 1, id - 7))
            );
        }
    }

    #[test]
    fn forgets_what_did_not_start_in_the_last_day() {
        let mut fixture = Fixture::started();
        let now = now();
        let old = event(now - DAY - 1, '+', 1, WORKER);
        let recent = event(now - DAY + 60, '+', 2, WORKER);
        let future = event(u64::MAX, '+', 3, WORKER);
        let repeated = event(now, '+', 1, WORKER);

        assert_eq!(
            fixture.append_and_read_all(old + &recent + &future + &repeated),
            all(3, 2, 0, 1)
        );
        assert_eq!(fixture.append_and_read_all(ends([1, 2])), all(0, 0, 1, 0));
    }

    #[test]
    fn forgets_what_a_dead_process_was_serving() {
        let mut fixture = Fixture::started();
        fixture.set_process(1, "systemd\n");
        for pid in 2..=3 {
            fixture.set_process(pid, "nginx\n");
        }
        fixture.set_process(4, "bash\n");
        let now = now();
        let content: String = (1..=10)
            .map(|id| event(now, '+', id, id as u32 / 2))
            .collect();

        assert_eq!(fixture.append_and_read_all(content), all(10, 6, 0, 4));
        fixture.end_process(2);
        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 2)));
        fixture.set_process(3, "nginx: worker\n");
        assert_eq!(fixture.append_and_read_all(ends([4, 6])), all(0, 0, 1, 1));
        fixture.end_process(1);
        fixture.end_process(3);
        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 1)));
    }

    #[test]
    fn a_process_that_cannot_be_read_is_alive() {
        let mut fixture = Fixture::started();
        fixture.set_process(1, "systemd\n");
        fs::create_dir_all(fixture.log.proc.join(format!("{WORKER}/comm"))).unwrap();

        assert_eq!(fixture.append_and_read_all(starts([1])), all(1, 1, 0, 1));
    }

    #[test]
    fn forgets_what_was_lost_before_the_first_reading() {
        let mut fixture = Fixture::with(event(now() - DAY - 1, '+', 1, 2) + &starts([2]));
        fixture.set_process(1, "systemd\n");

        assert_eq!(fixture.log.read(), Ok(all(0, 0, 0, 0)));
    }

    #[test]
    fn the_last_valid_line_tells_if_requests_count_at_their_end() {
        let mut fixture = Fixture::started();

        for (content, expected) in [
            (lines([1]), at_end(1, 1, 0)),
            (String::new(), at_end(0, 0, 0)),
            (starts([4]), all(1, 1, 0, 1)),
            (starts([5]) + &lines([1]), at_end(2, 0, 0)),
            (lines([3]) + &ends([4]), all(1, 1, 1, 1)),
            (ends([9]), all(0, 0, 0, 1)),
        ] {
            assert_eq!(fixture.append_and_read_all(&content), expected, "{content}");
        }
        assert_eq!(Fixture::with(lines([1])).log.read(), Ok(at_end(0, 0, 0)));
    }

    #[test]
    fn keeps_the_format_when_the_file_changes() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(lines([1])), at_end(1, 1, 0));

        fixture.replace("");

        assert_eq!(fixture.log.read(), Ok(at_end(0, 0, 0)));
    }

    #[test]
    fn rejects_a_wrong_start_or_end() {
        let id = "0123456789abcdef0123456789abcdef";
        let (short, sign) = (&id[1..], format!("+{}", &id[1..]));
        for rest in [
            "+".to_string(),
            "+ ".to_string(),
            format!("+ {id}"),
            format!("+ {id} "),
            format!("+ {id}  7"),
            format!("+  {id} 7"),
            format!("+ {id} 7 "),
            format!("+ {id} 7 7"),
            format!("+ {id} +7"),
            format!("+ {id} -7"),
            format!("+ {id} 7a"),
            format!("+ {id} 4294967296"),
            format!("* {id} 7"),
            format!("+- {id} 7"),
            format!("{id} 7"),
            format!("+ {short} 7"),
            format!("+ {id}0 7"),
            format!("+ {short}g 7"),
            format!("+ {sign} 7"),
            format!("+ {short}\u{e9} 7"),
            format!("+ {id} 7\r\r"),
        ] {
            let mut fixture = Fixture::started();

            assert_eq!(
                fixture.append_and_read(format!("1.000 1 {rest}\n")),
                BAD_FORMAT,
                "{rest:?}"
            );
            assert_eq!(fixture.append_and_read_all(starts([1])), all(1, 1, 0, 1));
        }
    }

    #[test]
    fn accepts_any_valid_start_and_end() {
        let mut fixture = Fixture::started();
        let now = now();
        let lower = "f".repeat(32);
        let upper = "F".repeat(32);

        assert_eq!(
            fixture.append_and_read_all(format!("{now}.000 {} + {lower} 4294967295\r\n", u64::MAX)),
            all(1, 1, 0, 1)
        );
        assert_eq!(
            fixture.append_and_read_all(format!("{now}.000 1 - {upper} 0\r\n")),
            all(0, 0, 1, 0)
        );
    }

    #[test]
    fn remembers_a_limited_number_of_requests_in_progress() {
        let limit = IN_PROGRESS_LIMIT as u64;
        let mut fixture = Fixture::started();

        let traffic = fixture.append_and_read_all(starts(0..limit + 10));
        assert_eq!(traffic, all(limit + 10, limit / 2 + 5, 0, limit));
        assert_eq!(
            fixture.append_and_read_all(ends([limit, 0]) + &starts([limit])),
            all(1, 0, 1, limit)
        );
    }

    #[test]
    fn finds_again_what_is_in_progress_when_too_much_is_pending() {
        let mut fixture = Fixture::started();
        assert_eq!(fixture.append_and_read_all(starts([1, 2])), all(2, 2, 0, 2));

        fixture.resize(PENDING_LIMIT + 1024);
        fixture.append("\n".to_string() + &starts([3, 4, 5]) + &ends([4]));

        assert_eq!(fixture.log.read(), Err("log grew too fast"));
        assert_eq!(fixture.append_and_read_all(ends([1, 3])), all(0, 0, 1, 1));
    }

    #[test]
    fn reads_the_tail_once_even_in_another_format() {
        let mut fixture = Fixture::with("secret\n".repeat(TAIL as usize / 4));
        let len = fs::metadata(&fixture.path).unwrap().len();

        assert_eq!(fixture.read(), BAD_FORMAT);
        assert_eq!(fixture.log.cursor.as_ref().unwrap().position, len);
        assert_eq!(fixture.read(), BAD_FORMAT);
    }
}
