use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::{args::Source, log::Traffic, status::Status};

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
pub enum Reading {
    Endpoint(Result<Status, String>),
    File(Result<Traffic, &'static str>),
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
    pub feed: Feed,
    pub status: Option<Status>,
    pub accepted: Option<u64>,
    pub finished: Option<u64>,
    pub counted_at_the_end: bool,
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
            feed: Feed::default(),
            status: None,
            accepted: None,
            finished: None,
            counted_at_the_end: false,
            requests: Series::default(),
            connections: Series::default(),
            dropped: Series::default(),
            active: Series::default(),
        }
    }

    pub fn record(&mut self, at: Instant, reading: Reading) {
        match (self.source, reading) {
            (Source::Endpoint, Reading::Endpoint(Ok(status))) => self.record_status(at, status),
            (Source::Endpoint, Reading::Endpoint(Err(error))) => self.record_error(error),
            (Source::File, Reading::File(Ok(traffic))) => self.record_traffic(at, traffic),
            (Source::File, Reading::File(Err(error))) => self.record_error(error.to_string()),
            _ => {}
        }
    }

    fn record_traffic(&mut self, at: Instant, traffic: Traffic) {
        self.add_rates(self.feed.elapsed(at).map(|elapsed| (traffic, elapsed)));
        match traffic.in_progress {
            Some(count) => self.active.add(count as f64, 1.0),
            None => self.active.push(None),
        }
        self.counted_at_the_end = traffic.in_progress.is_none();
        self.accepted = Some(add_total(self.accepted, traffic.connections));
        self.finished = Some(add_total(self.finished, traffic.finished));
        self.feed.update(at);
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
        self.add_rates(increase.map(|increase| (increase.traffic, increase.elapsed)));

        self.accepted = Some(status.accepts);
        self.status = Some(status);
        self.feed.update(at);
    }

    fn increase(&self, at: Instant, status: &Status) -> Option<Increase> {
        if self.feed.error.is_some() {
            return None;
        }
        let previous = self.status?;
        let elapsed = self.feed.elapsed(at)?;
        if status.handled < previous.handled {
            return None;
        }
        let requests = status.requests.checked_sub(previous.requests)?;
        let connections = status.accepts.checked_sub(previous.accepts)?;
        Some(Increase {
            traffic: Traffic {
                requests: requests.saturating_sub(1),
                connections: connections.saturating_sub(1),
                ..Traffic::default()
            },
            dropped: status.dropped().saturating_sub(previous.dropped()),
            elapsed,
        })
    }

    fn record_error(&mut self, error: String) {
        self.requests.push(None);
        self.connections.push(None);
        self.dropped.push(None);
        self.active.push(None);
        self.feed.error = Some(error);
    }
}

fn add_total(total: Option<u64>, increase: u64) -> u64 {
    total.map_or(0, |total| total.saturating_add(increase))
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
            self.record(after_ms, Reading::Endpoint(Ok(status)));
        }

        fn fail(&mut self, after_ms: u64) {
            self.record(after_ms, Reading::Endpoint(Err("timed out".to_string())));
        }

        fn read_log(&mut self, after_ms: u64, traffic: Traffic) {
            self.record(after_ms, Reading::File(Ok(traffic)));
        }

        fn fail_log(&mut self, after_ms: u64) {
            self.record(after_ms, Reading::File(Err("log not found")));
        }

        fn problem(&self) -> Option<&str> {
            self.metrics.feed.error.as_deref()
        }
    }

    fn traffic(requests: u64, connections: u64) -> Traffic {
        Traffic {
            requests,
            connections,
            ..Traffic::default()
        }
    }

    fn progress(finished: u64, in_progress: u64) -> Traffic {
        Traffic {
            finished,
            in_progress: Some(in_progress),
            ..traffic(5, 5)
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
        assert_eq!(metrics.feed.updated_at, None);
        assert_eq!(metrics.feed.error, None);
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
        assert_eq!(metrics.feed.updated_at, Some(session.now));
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
        assert_eq!(metrics.feed.updated_at, Some(read_at));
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
        assert_eq!(metrics.feed.updated_at, None);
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

        session.read_log(0, progress(3, 4));

        let metrics = &session.metrics;
        for series in [&metrics.requests, &metrics.connections] {
            assert_eq!(history(series), [None]);
            assert_eq!(series.average(), None);
        }
        assert_eq!(metrics.accepted, Some(0));
        assert_eq!(metrics.finished, Some(0));
        assert_eq!(metrics.active.current(), Some(4.0));
        assert_eq!(metrics.feed.updated_at, Some(session.now));
        assert_eq!(session.problem(), None);
    }

    #[test]
    fn with_a_log_the_rates_use_the_real_time() {
        let mut session = Session::with(Source::File);

        session.read_log(0, traffic(0, 0));
        session.read_log(2500, traffic(50, 5));
        session.read_log(1000, traffic(0, 0));
        session.read_log(1000, traffic(3, 2));

        let metrics = &session.metrics;
        assert_eq!(
            history(&metrics.requests),
            [None, Some(20.0), Some(0.0), Some(3.0)]
        );
        assert_eq!(
            history(&metrics.connections),
            [None, Some(2.0), Some(0.0), Some(2.0)]
        );
        assert_eq!(metrics.accepted, Some(7));
        assert_eq!(metrics.status, None);
    }

    #[test]
    fn a_log_tells_what_is_in_progress_and_what_has_finished() {
        let mut session = Session::with(Source::File);

        for (finished, in_progress) in [(0, 2), (1, 9), (4, 1)] {
            session.read_log(1000, progress(finished, in_progress));
        }
        session.fail_log(1000);

        let metrics = &session.metrics;
        assert_eq!(
            history(&metrics.active),
            [Some(2.0), Some(9.0), Some(1.0), None]
        );
        assert_eq!(metrics.active.current(), Some(1.0));
        assert_eq!(metrics.active.average(), Some(4.0));
        assert_eq!(metrics.active.maximum(), Some(9.0));
        assert_eq!(metrics.finished, Some(5));
    }

    #[test]
    fn a_log_may_only_count_requests_at_the_end() {
        let mut session = Session::with(Source::File);
        assert!(!session.metrics.counted_at_the_end);

        session.read_log(0, traffic(0, 0));
        assert!(session.metrics.counted_at_the_end);
        session.fail_log(1000);
        assert!(session.metrics.counted_at_the_end);

        session.read_log(1000, progress(0, 3));
        assert!(!session.metrics.counted_at_the_end);
        assert_eq!(history(&session.metrics.active), [None, None, Some(3.0)]);
    }

    #[test]
    fn a_failed_log_is_made_up_for_later() {
        let mut session = Session::with(Source::File);
        session.read_log(0, traffic(0, 0));
        session.read_log(1000, traffic(10, 1));
        let read_at = session.now;

        session.fail_log(1000);

        let metrics = &session.metrics;
        assert_eq!(session.problem(), Some("log not found"));
        assert_eq!(metrics.feed.updated_at, Some(read_at));
        assert_eq!(metrics.requests.current(), Some(10.0));
        assert_eq!(metrics.accepted, Some(1));

        session.fail_log(1500);
        session.read_log(1500, traffic(80, 8));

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
    fn a_log_failing_from_the_start_has_no_totals() {
        let mut session = Session::with(Source::File);

        session.fail_log(0);

        assert_eq!(session.metrics.accepted, None);
        assert_eq!(session.metrics.finished, None);
        assert_eq!(session.metrics.feed.updated_at, None);

        session.read_log(1000, traffic(0, 0));
        session.read_log(1000, traffic(5, 1));

        let metrics = &session.metrics;
        assert_eq!(history(&metrics.requests), [None, None, Some(5.0)]);
        assert_eq!(metrics.accepted, Some(1));
    }

    #[test]
    fn a_reading_of_another_source_is_ignored() {
        for (source, reading) in [
            (Source::File, Reading::Endpoint(Ok(counters(1, 1, 1)))),
            (
                Source::File,
                Reading::Endpoint(Err("timed out".to_string())),
            ),
            (Source::Endpoint, Reading::File(Ok(traffic(1, 1)))),
            (Source::Endpoint, Reading::File(Err("log not found"))),
        ] {
            let mut session = Session::with(source);

            session.record(0, reading);

            let metrics = &session.metrics;
            assert_eq!(metrics.status, None);
            assert_eq!(metrics.accepted, None);
            assert_eq!(metrics.feed.updated_at, None);
            assert_eq!(session.problem(), None);
            assert_eq!(metrics.requests.history().len(), 0);
            assert_eq!(metrics.active.history().len(), 0);
        }
    }

    #[test]
    fn the_highest_traffic_does_not_overflow() {
        let mut session = Session::with(Source::File);
        let highest = Traffic {
            requests: u64::MAX,
            connections: u64::MAX,
            finished: u64::MAX,
            in_progress: Some(u64::MAX),
        };

        for _ in 0..3 {
            session.read_log(1, highest);
        }
        session.read_log(0, highest);

        let metrics = &session.metrics;
        assert_eq!(metrics.accepted, Some(u64::MAX));
        assert_eq!(metrics.finished, Some(u64::MAX));
        assert_eq!(metrics.requests.current(), None);
        assert!(metrics.requests.average().unwrap().is_finite());
    }
}
