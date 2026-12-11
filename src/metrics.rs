use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::status::Status;

const HISTORY: usize = 512;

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

    fn add_rate(&mut self, increase: u64, elapsed: Duration) {
        let seconds = elapsed.as_secs_f64();
        self.add(increase as f64 / seconds, seconds);
    }

    fn restart(&mut self) {
        self.current = None;
        self.push(None);
    }

    fn push(&mut self, sample: Option<f64>) {
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(sample);
    }
}

#[derive(Debug, Clone, Default)]
pub struct Metrics {
    pub status: Option<Status>,
    pub updated_at: Option<Instant>,
    pub error: Option<String>,
    pub requests: Series,
    pub connections: Series,
    pub dropped: Series,
    pub active: Series,
}

struct Increase {
    requests: u64,
    connections: u64,
    dropped: u64,
    elapsed: Duration,
}

impl Metrics {
    pub fn record(&mut self, at: Instant, result: Result<Status, String>) {
        match result {
            Ok(status) => self.record_status(at, status),
            Err(error) => self.record_error(error),
        }
    }

    fn record_status(&mut self, at: Instant, mut status: Status) {
        status.active = status.active.saturating_sub(1);
        status.writing = status.writing.saturating_sub(1);

        match self.increase(at, &status) {
            Some(increase) => {
                let elapsed = increase.elapsed;
                self.requests.add_rate(increase.requests, elapsed);
                self.connections.add_rate(increase.connections, elapsed);
                self.dropped.add_rate(increase.dropped, elapsed);
            }
            None => {
                self.requests.restart();
                self.connections.restart();
                self.dropped.restart();
            }
        }
        self.active.add(status.active as f64, 1.0);

        self.status = Some(status);
        self.updated_at = Some(at);
        self.error = None;
    }

    fn increase(&self, at: Instant, status: &Status) -> Option<Increase> {
        if self.error.is_some() {
            return None;
        }
        let previous = self.status?;
        let elapsed = at.saturating_duration_since(self.updated_at?);
        if elapsed.is_zero() || status.handled < previous.handled {
            return None;
        }
        let requests = status.requests.checked_sub(previous.requests)?;
        let connections = status.accepts.checked_sub(previous.accepts)?;
        Some(Increase {
            requests: requests.saturating_sub(1),
            connections: connections.saturating_sub(1),
            dropped: status.dropped().saturating_sub(previous.dropped()),
            elapsed,
        })
    }

    fn record_error(&mut self, error: String) {
        for series in [
            &mut self.requests,
            &mut self.connections,
            &mut self.dropped,
            &mut self.active,
        ] {
            series.push(None);
        }
        self.error = Some(error);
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
            Self {
                metrics: Metrics::default(),
                now: Instant::now(),
            }
        }

        fn read(&mut self, after_ms: u64, status: Status) {
            self.now += Duration::from_millis(after_ms);
            self.metrics.record(self.now, Ok(status));
        }

        fn fail(&mut self, after_ms: u64) {
            self.now += Duration::from_millis(after_ms);
            self.metrics.record(self.now, Err("timed out".to_string()));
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
        let metrics = Metrics::default();

        assert_eq!(metrics.status, None);
        assert_eq!(metrics.updated_at, None);
        assert_eq!(metrics.error, None);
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
        assert_eq!(metrics.updated_at, Some(session.now));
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
        assert_eq!(metrics.error.as_deref(), Some("timed out"));
        assert_eq!(metrics.updated_at, Some(read_at));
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
        assert_eq!(session.metrics.error, None);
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
        assert_eq!(metrics.updated_at, None);
        assert_eq!(metrics.error.as_deref(), Some("timed out"));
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
}
