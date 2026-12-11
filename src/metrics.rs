use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{args::Source, log::Traffic, status::Status};

pub const ENDPOINT_PREFIX: &str = "endpoint: ";

const HISTORY: usize = 1024;

#[derive(Debug, Clone, Default)]
pub struct Series {
    history: VecDeque<Option<f64>>,
    current: Option<f64>,
    maximum: Option<f64>,
    weighted_sum: f64,
    total_weight: f64,
}

impl Series {
    pub fn current(&self) -> Option<f64> {
        self.current
    }

    pub fn average(&self) -> Option<f64> {
        (self.total_weight > 0.0).then(|| self.weighted_sum / self.total_weight)
    }

    pub fn maximum(&self) -> Option<f64> {
        self.maximum
    }

    pub fn history(&self) -> impl DoubleEndedIterator<Item = Option<f64>> + ExactSizeIterator + '_ {
        self.history.iter().copied()
    }

    fn add(&mut self, value: f64, weight: f64) {
        self.current = Some(value);
        self.maximum = Some(self.maximum.map_or(value, |maximum| maximum.max(value)));
        self.weighted_sum += value * weight;
        self.total_weight += weight;
        self.push(Some(value));
    }

    fn add_rate(&mut self, increase: Option<(u64, Duration)>) {
        match increase {
            Some((increase, elapsed)) => {
                let seconds = elapsed.as_secs_f64();
                self.add(increase as f64 / seconds, seconds);
            }
            None => {
                self.current = None;
                self.push(None);
            }
        }
    }

    fn push(&mut self, sample: Option<f64>) {
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(sample);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reading {
    pub status: Result<Status, String>,
    pub traffic: Option<Result<Traffic, &'static str>>,
}

#[derive(Debug, Clone, Default)]
pub struct Feed {
    pub updated_at: Option<Instant>,
    pub error: Option<String>,
}

impl Feed {
    fn elapsed(&self, at: Instant) -> Option<Duration> {
        let elapsed = at.saturating_duration_since(self.updated_at?);
        (!elapsed.is_zero()).then_some(elapsed)
    }

    fn update(&mut self, at: Instant) {
        self.updated_at = Some(at);
        self.error = None;
    }
}

#[derive(Debug, Clone)]
pub struct Metrics {
    source: Source,
    endpoint: Feed,
    log: Feed,
    pub status: Option<Status>,
    pub accepted: Option<u64>,
    pub requests: Series,
    pub connections: Series,
    pub dropped: Series,
    pub active: Series,
}

struct Increase {
    traffic: Traffic,
    dropped: u64,
    elapsed: Duration,
}

impl Metrics {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            endpoint: Feed::default(),
            log: Feed::default(),
            status: None,
            accepted: None,
            requests: Series::default(),
            connections: Series::default(),
            dropped: Series::default(),
            active: Series::default(),
        }
    }

    pub fn feed(&self) -> &Feed {
        match self.source {
            Source::Endpoint => &self.endpoint,
            Source::File => &self.log,
        }
    }

    pub fn problem(&self) -> Option<&Feed> {
        let feeds = [self.feed(), &self.endpoint];
        feeds.into_iter().find(|feed| feed.error.is_some())
    }

    pub fn record(&mut self, at: Instant, reading: Reading) {
        match (self.source, reading.traffic) {
            (Source::Endpoint, None) => {}
            (Source::File, Some(Ok(traffic))) => self.record_traffic(at, traffic),
            (Source::File, Some(Err(error))) => self.record_log_error(error),
            _ => return,
        }
        match reading.status {
            Ok(status) => self.record_status(at, status),
            Err(error) => self.record_error(error),
        }
    }

    fn record_traffic(&mut self, at: Instant, traffic: Traffic) {
        self.add_rates(self.log.elapsed(at).map(|elapsed| (traffic, elapsed)));
        let accepted = self
            .accepted
            .map(|sum| sum.saturating_add(traffic.connections));
        self.accepted = Some(accepted.unwrap_or(0));
        self.log.update(at);
    }

    fn record_log_error(&mut self, error: &str) {
        self.requests.push(None);
        self.connections.push(None);
        self.log.error = Some(error.to_string());
    }

    fn add_rates(&mut self, increase: Option<(Traffic, Duration)>) {
        self.requests
            .add_rate(increase.map(|(traffic, elapsed)| (traffic.requests, elapsed)));
        self.connections
            .add_rate(increase.map(|(traffic, elapsed)| (traffic.connections, elapsed)));
    }

    fn record_status(&mut self, at: Instant, mut status: Status) {
        status.active = status.active.saturating_sub(1);
        status.writing = status.writing.saturating_sub(1);

        let increase = self.increase(at, &status);
        let dropped = increase
            .as_ref()
            .map(|increase| (increase.dropped, increase.elapsed));
        self.dropped.add_rate(dropped);
        self.active.add(status.active as f64, 1.0);
        if self.source == Source::Endpoint {
            self.add_rates(increase.map(|increase| (increase.traffic, increase.elapsed)));
            self.accepted = Some(status.accepts);
        }

        self.status = Some(status);
        self.endpoint.update(at);
    }

    fn increase(&self, at: Instant, status: &Status) -> Option<Increase> {
        if self.endpoint.error.is_some() {
            return None;
        }
        let previous = self.status?;
        let elapsed = self.endpoint.elapsed(at)?;
        if status.handled < previous.handled {
            return None;
        }
        let requests = status.requests.checked_sub(previous.requests)?;
        let connections = status.accepts.checked_sub(previous.accepts)?;
        Some(Increase {
            traffic: Traffic {
                requests: requests.saturating_sub(1),
                connections: connections.saturating_sub(1),
            },
            dropped: status.dropped().saturating_sub(previous.dropped()),
            elapsed,
        })
    }

    fn record_error(&mut self, error: String) {
        self.dropped.push(None);
        self.active.push(None);
        self.endpoint.error = Some(match self.source {
            Source::Endpoint => {
                self.requests.push(None);
                self.connections.push(None);
                error
            }
            Source::File => format!("{ENDPOINT_PREFIX}{error}"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Session {
        metrics: Metrics,
        now: Instant,
    }

    impl Session {
        fn new() -> Self {
            Self::with(Source::Endpoint)
        }

        fn with(source: Source) -> Self {
            Self {
                metrics: Metrics::new(source),
                now: Instant::now(),
            }
        }

        fn record(&mut self, after_ms: u64, reading: Reading) {
            self.now += Duration::from_millis(after_ms);
            self.metrics.record(self.now, reading);
        }

        fn read(&mut self, after_ms: u64, status: Status) {
            self.record(after_ms, from_endpoint(Ok(status)));
        }

        fn fail(&mut self, after_ms: u64) {
            self.record(after_ms, from_endpoint(Err("timed out".to_string())));
        }

        fn read_both(&mut self, after_ms: u64, status: Status, traffic: Traffic) {
            self.record(after_ms, from_both(Ok(status), Ok(traffic)));
        }

        fn fail_endpoint(&mut self, after_ms: u64, traffic: Traffic) {
            self.record(after_ms, from_both(Err("timed out"), Ok(traffic)));
        }

        fn fail_log(&mut self, after_ms: u64, status: Status) {
            self.record(after_ms, from_both(Ok(status), Err("log not found")));
        }

        fn fail_both(&mut self, after_ms: u64) {
            self.record(after_ms, from_both(Err("timed out"), Err("log not found")));
        }

        fn problem(&self) -> Option<&str> {
            self.metrics.problem()?.error.as_deref()
        }
    }

    fn from_endpoint(status: Result<Status, String>) -> Reading {
        Reading {
            status,
            traffic: None,
        }
    }

    fn from_both(status: Result<Status, &str>, traffic: Result<Traffic, &'static str>) -> Reading {
        Reading {
            status: status.map_err(str::to_string),
            traffic: Some(traffic),
        }
    }

    fn traffic(requests: u64, connections: u64) -> Traffic {
        Traffic {
            requests,
            connections,
        }
    }

    fn counters(accepts: u64, handled: u64, requests: u64) -> Status {
        Status {
            active: 5,
            accepts,
            handled,
            requests,
            reading: 1,
            writing: 2,
            waiting: 2,
        }
    }

    fn history(series: &Series) -> Vec<Option<f64>> {
        series.history().collect()
    }

    #[test]
    fn starts_empty() {
        let metrics = Metrics::new(Source::Endpoint);

        assert_eq!(metrics.status, None);
        assert_eq!(metrics.accepted, None);
        assert_eq!(metrics.feed().updated_at, None);
        assert!(metrics.problem().is_none());
        assert_eq!(metrics.requests.current(), None);
        assert_eq!(metrics.requests.average(), None);
        assert_eq!(metrics.requests.maximum(), None);
        assert_eq!(metrics.requests.history().len(), 0);
    }

    #[test]
    fn first_reading_has_no_rates() {
        let mut session = Session::new();

        session.read(0, counters(1000, 900, 5000));

        let metrics = &session.metrics;
        for series in [&metrics.requests, &metrics.connections, &metrics.dropped] {
            assert_eq!(series.current(), None);
            assert_eq!(series.average(), None);
            assert_eq!(series.maximum(), None);
            assert_eq!(history(series), [None]);
        }
        assert_eq!(metrics.active.current(), Some(4.0));
        assert_eq!(metrics.feed().updated_at, Some(session.now));
    }

    #[test]
    fn rates_use_the_real_time_and_exclude_the_own_request() {
        let mut session = Session::new();

        session.read(0, counters(100, 100, 200));
        session.read(2500, counters(111, 106, 226));

        let metrics = &session.metrics;
        assert_eq!(metrics.requests.current(), Some(10.0));
        assert_eq!(metrics.connections.current(), Some(4.0));
        assert_eq!(metrics.dropped.current(), Some(2.0));
    }

    #[test]
    fn no_traffic_is_zero() {
        let mut session = Session::new();

        session.read(0, counters(1, 1, 1));
        session.read(1000, counters(2, 2, 2));
        session.read(1000, counters(2, 2, 2));

        let metrics = &session.metrics;
        for series in [&metrics.requests, &metrics.connections, &metrics.dropped] {
            assert_eq!(history(series), [None, Some(0.0), Some(0.0)]);
            assert_eq!(series.average(), Some(0.0));
            assert_eq!(series.maximum(), Some(0.0));
        }
    }

    #[test]
    fn own_connection_is_not_shown() {
        let mut session = Session::new();

        session.read(0, counters(1, 1, 1));

        let status = session.metrics.status.unwrap();
        assert_eq!(status.active, 4);
        assert_eq!(status.writing, 1);
        assert_eq!(status.accepts, 1);
        assert_eq!(session.metrics.accepted, Some(1));
        assert_eq!(status.requests, 1);
    }

    #[test]
    fn own_connection_never_goes_below_zero() {
        let mut session = Session::new();

        session.read(
            0,
            Status {
                active: 0,
                writing: 0,
                ..counters(1, 1, 1)
            },
        );

        let status = session.metrics.status.unwrap();
        assert_eq!(status.active, 0);
        assert_eq!(status.writing, 0);
        assert_eq!(session.metrics.active.current(), Some(0.0));
    }

    #[test]
    fn any_counter_going_backwards_restarts() {
        for backwards in [
            counters(105, 106, 300),
            counters(200, 105, 300),
            counters(200, 200, 110),
        ] {
            let mut session = Session::new();
            session.read(0, counters(100, 100, 100));
            session.read(1000, counters(106, 106, 111));

            session.read(1000, backwards);

            let metrics = &session.metrics;
            assert_eq!(history(&metrics.requests), [None, Some(10.0), None]);
            assert_eq!(metrics.requests.average(), Some(10.0));
            assert_eq!(metrics.requests.maximum(), Some(10.0));
            for series in [&metrics.requests, &metrics.connections, &metrics.dropped] {
                assert_eq!(series.current(), None);
            }
            assert_eq!(metrics.active.current(), Some(4.0));
        }
    }

    #[test]
    fn rates_come_back_after_a_restart() {
        let mut session = Session::new();
        session.read(0, counters(1000, 1000, 9000));

        session.read(1000, counters(1, 1, 1));
        session.read(1000, counters(3, 3, 7));

        assert_eq!(session.metrics.requests.current(), Some(5.0));
        assert_eq!(session.metrics.requests.maximum(), Some(5.0));
        assert_eq!(session.metrics.connections.current(), Some(1.0));
    }

    #[test]
    fn a_failure_keeps_the_last_reading() {
        let mut session = Session::new();
        session.read(0, counters(1, 1, 1));
        session.read(1000, counters(2, 2, 12));
        let read_at = session.now;

        session.fail(1000);

        let metrics = &session.metrics;
        assert_eq!(session.problem(), Some("timed out"));
        assert_eq!(metrics.feed().updated_at, Some(read_at));
        assert_eq!(metrics.status.unwrap().requests, 12);
        assert_eq!(metrics.requests.current(), Some(10.0));
        for series in [
            &metrics.requests,
            &metrics.connections,
            &metrics.dropped,
            &metrics.active,
        ] {
            assert_eq!(series.history().len(), 3);
            assert_eq!(series.history().next_back(), Some(None));
        }
    }

    #[test]
    fn recovers_after_a_failure_with_a_new_baseline() {
        let mut session = Session::new();
        session.read(0, counters(1, 1, 1));
        session.read(1000, counters(2, 2, 12));
        session.fail(1000);

        session.read(1000, counters(900, 900, 9000));
        assert_eq!(session.problem(), None);
        assert_eq!(session.metrics.requests.current(), None);

        session.read(1000, counters(901, 901, 9021));
        let requests = &session.metrics.requests;
        assert_eq!(
            history(requests),
            [None, Some(10.0), None, None, Some(20.0)]
        );
        assert_eq!(requests.average(), Some(15.0));
        assert_eq!(requests.maximum(), Some(20.0));
    }

    #[test]
    fn failing_from_the_start_shows_no_reading() {
        let mut session = Session::new();

        session.fail(0);

        let metrics = &session.metrics;
        assert_eq!(metrics.status, None);
        assert_eq!(metrics.feed().updated_at, None);
        assert_eq!(session.problem(), Some("timed out"));
        assert_eq!(history(&metrics.active), [None]);
    }

    #[test]
    fn the_average_of_a_rate_weighs_time() {
        let mut session = Session::new();

        session.read(0, counters(1, 1, 0));
        session.read(1000, counters(2, 2, 101));
        session.read(3000, counters(3, 3, 162));

        let requests = &session.metrics.requests;
        assert_eq!(requests.current(), Some(20.0));
        assert_eq!(requests.maximum(), Some(100.0));
        assert_eq!(requests.average(), Some(40.0));
    }

    #[test]
    fn the_average_of_active_ignores_time() {
        let mut session = Session::new();

        for (after_ms, active) in [(0, 1), (1000, 21), (9000, 11)] {
            session.read(
                after_ms,
                Status {
                    active,
                    ..counters(1, 1, 1)
                },
            );
        }

        let active = &session.metrics.active;
        assert_eq!(active.current(), Some(10.0));
        assert_eq!(active.average(), Some(10.0));
        assert_eq!(active.maximum(), Some(20.0));
    }

    #[test]
    fn no_elapsed_time_gives_no_rate() {
        let mut session = Session::new();

        session.read(0, counters(1, 1, 1));
        session.read(0, counters(50, 50, 50));

        assert_eq!(session.metrics.requests.current(), None);
        assert_eq!(session.metrics.requests.maximum(), None);
    }

    #[test]
    fn the_highest_counters_do_not_overflow() {
        let mut session = Session::new();
        let highest = Status {
            active: u64::MAX,
            reading: u64::MAX,
            writing: u64::MAX,
            waiting: u64::MAX,
            ..counters(u64::MAX, 0, u64::MAX)
        };

        session.read(0, counters(0, 0, 0));
        session.read(1, highest);
        session.read(1, highest);

        let metrics = &session.metrics;
        for series in [&metrics.requests, &metrics.connections, &metrics.dropped] {
            assert_eq!(series.current(), Some(0.0));
            assert!(series.maximum().unwrap() > u64::MAX as f64);
            assert!(series.average().unwrap().is_finite());
        }
        assert_eq!(metrics.active.maximum(), Some(u64::MAX as f64));
    }

    #[test]
    fn history_is_bounded() {
        let mut session = Session::new();

        for reading in 0..HISTORY as u64 + 10 {
            session.read(1000, counters(1, 1, reading * reading));
        }

        let requests = &session.metrics.requests;
        assert_eq!(requests.history().len(), HISTORY);
        assert_eq!(requests.history().next_back(), Some(requests.current()));
        assert!(requests.history().all(|sample| sample.is_some()));
    }

    #[test]
    fn the_first_reading_of_a_log_only_sets_a_baseline() {
        let mut session = Session::with(Source::File);

        session.read_both(0, counters(1000, 900, 5000), traffic(3, 2));

        let metrics = &session.metrics;
        for series in [&metrics.requests, &metrics.connections, &metrics.dropped] {
            assert_eq!(history(series), [None]);
            assert_eq!(series.average(), None);
        }
        assert_eq!(metrics.accepted, Some(0));
        assert_eq!(metrics.active.current(), Some(4.0));
        assert_eq!(metrics.feed().updated_at, Some(session.now));
        assert_eq!(session.problem(), None);
    }

    #[test]
    fn with_a_log_only_the_status_comes_from_the_endpoint() {
        let mut session = Session::with(Source::File);

        session.read_both(0, counters(100, 100, 200), traffic(0, 0));
        session.read_both(2500, counters(111, 106, 226), traffic(50, 5));
        session.read_both(1000, counters(1, 1, 1), traffic(0, 0));
        session.read_both(1000, counters(5, 3, 9), traffic(3, 2));

        let metrics = &session.metrics;
        assert_eq!(
            history(&metrics.requests),
            [None, Some(20.0), Some(0.0), Some(3.0)]
        );
        assert_eq!(
            history(&metrics.connections),
            [None, Some(2.0), Some(0.0), Some(2.0)]
        );
        assert_eq!(
            history(&metrics.dropped),
            [None, Some(2.0), None, Some(2.0)]
        );
        assert_eq!(metrics.active.history().len(), 4);
        assert_eq!(metrics.accepted, Some(7));
        assert_eq!(metrics.status.unwrap().accepts, 5);
    }

    #[test]
    fn a_failed_log_is_made_up_for_later() {
        let mut session = Session::with(Source::File);
        session.read_both(0, counters(1, 1, 1), traffic(0, 0));
        session.read_both(1000, counters(2, 2, 2), traffic(10, 1));
        let read_at = session.now;

        session.fail_log(1000, counters(5, 3, 3));

        let metrics = &session.metrics;
        assert_eq!(session.problem(), Some("log not found"));
        assert_eq!(metrics.feed().error.as_deref(), Some("log not found"));
        assert_eq!(metrics.feed().updated_at, Some(read_at));
        assert_eq!(metrics.requests.current(), Some(10.0));
        assert_eq!(metrics.accepted, Some(1));
        assert_eq!(history(&metrics.dropped), [None, Some(0.0), Some(2.0)]);
        assert_eq!(metrics.active.history().len(), 3);

        session.fail_log(1500, counters(6, 4, 4));
        session.read_both(1500, counters(7, 5, 5), traffic(80, 8));

        let metrics = &session.metrics;
        assert_eq!(session.problem(), None);
        assert_eq!(
            history(&metrics.requests),
            [None, Some(10.0), None, None, Some(20.0)]
        );
        assert_eq!(
            history(&metrics.connections),
            [None, Some(1.0), None, None, Some(2.0)]
        );
        assert_eq!(metrics.requests.average(), Some(18.0));
        assert_eq!(metrics.accepted, Some(9));
    }

    #[test]
    fn a_failed_endpoint_does_not_touch_the_log() {
        let mut session = Session::with(Source::File);
        session.read_both(0, counters(1, 1, 1), traffic(0, 0));
        session.read_both(1000, counters(5, 3, 3), traffic(10, 1));

        session.fail_endpoint(1000, traffic(20, 2));

        let metrics = &session.metrics;
        assert_eq!(session.problem(), Some("endpoint: timed out"));
        assert_eq!(metrics.feed().error, None);
        assert_eq!(metrics.feed().updated_at, Some(session.now));
        assert_eq!(metrics.accepted, Some(3));
        assert_eq!(metrics.dropped.current(), Some(2.0));
        assert_eq!(metrics.active.history().next_back(), Some(None));

        session.read_both(1000, counters(9, 4, 9), traffic(30, 3));
        session.read_both(1000, counters(12, 6, 12), traffic(40, 4));

        let metrics = &session.metrics;
        assert_eq!(session.problem(), None);
        assert_eq!(
            history(&metrics.requests),
            [None, Some(10.0), Some(20.0), Some(30.0), Some(40.0)]
        );
        assert_eq!(
            history(&metrics.dropped),
            [None, Some(2.0), None, None, Some(1.0)]
        );
    }

    #[test]
    fn the_problem_of_the_log_comes_first() {
        let mut session = Session::with(Source::File);
        session.read_both(0, counters(1, 1, 1), traffic(0, 0));

        session.fail_both(1000);
        assert_eq!(session.problem(), Some("log not found"));

        session.fail_endpoint(1000, traffic(0, 0));
        assert_eq!(session.problem(), Some("endpoint: timed out"));

        session.fail_log(1000, counters(1, 1, 1));
        assert_eq!(session.problem(), Some("log not found"));
    }

    #[test]
    fn a_log_failing_from_the_start_has_nothing_accepted() {
        let mut session = Session::with(Source::File);

        session.fail_log(0, counters(1, 1, 1));

        assert_eq!(session.metrics.accepted, None);
        assert_eq!(session.metrics.feed().updated_at, None);
        assert!(session.metrics.status.is_some());

        session.read_both(1000, counters(2, 2, 2), traffic(0, 0));
        session.read_both(1000, counters(3, 3, 3), traffic(5, 1));

        let metrics = &session.metrics;
        assert_eq!(history(&metrics.requests), [None, None, Some(5.0)]);
        assert_eq!(metrics.accepted, Some(1));
    }

    #[test]
    fn a_reading_of_another_source_is_ignored() {
        for (source, reading) in [
            (Source::File, from_endpoint(Ok(counters(1, 1, 1)))),
            (Source::File, from_endpoint(Err("timed out".to_string()))),
            (
                Source::Endpoint,
                from_both(Ok(counters(1, 1, 1)), Ok(traffic(1, 1))),
            ),
            (
                Source::Endpoint,
                from_both(Err("timed out"), Err("log not found")),
            ),
        ] {
            let mut session = Session::with(source);

            session.record(0, reading);

            let metrics = &session.metrics;
            assert_eq!(metrics.status, None);
            assert_eq!(metrics.accepted, None);
            assert_eq!(metrics.feed().updated_at, None);
            assert_eq!(session.problem(), None);
            assert_eq!(metrics.requests.history().len(), 0);
            assert_eq!(metrics.active.history().len(), 0);
        }
    }

    #[test]
    fn the_highest_traffic_does_not_overflow() {
        let mut session = Session::with(Source::File);
        let highest = traffic(u64::MAX, u64::MAX);

        for _ in 0..3 {
            session.read_both(1, counters(1, 1, 1), highest);
        }
        session.read_both(0, counters(1, 1, 1), highest);

        let metrics = &session.metrics;
        assert_eq!(metrics.accepted, Some(u64::MAX));
        assert_eq!(metrics.requests.current(), None);
        assert!(metrics.requests.average().unwrap().is_finite());
    }
}
