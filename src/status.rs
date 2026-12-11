use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub active: u64,
    pub accepts: u64,
    pub handled: u64,
    pub requests: u64,
    pub reading: u64,
    pub writing: u64,
    pub waiting: u64,
}

impl Status {
    pub fn dropped(&self) -> u64 {
        self.accepts.saturating_sub(self.handled)
    }

    pub fn requests_per_connection(&self) -> Option<f64> {
        (self.handled > 0).then(|| self.requests as f64 / self.handled as f64)
    }
}

impl FromStr for Status {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse(text).ok_or("not a stub_status page")
    }
}

fn parse(text: &str) -> Option<Status> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [
        "Active",
        "connections:",
        active,
        "server",
        "accepts",
        "handled",
        "requests",
        accepts,
        handled,
        requests,
        "Reading:",
        reading,
        "Writing:",
        writing,
        "Waiting:",
        waiting,
    ] = words[..]
    else {
        return None;
    };
    Some(Status {
        active: active.parse().ok()?,
        accepts: accepts.parse().ok()?,
        handled: handled.parse().ok()?,
        requests: requests.parse().ok()?,
        reading: reading.parse().ok()?,
        writing: writing.parse().ok()?,
        waiting: waiting.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "Active connections: 291 \n\
        server accepts handled requests\n \
        16630948 16630940 31070465 \n\
        Reading: 6 Writing: 179 Waiting: 106 \n";

    const STATUS: Status = Status {
        active: 291,
        accepts: 16630948,
        handled: 16630940,
        requests: 31070465,
        reading: 6,
        writing: 179,
        waiting: 106,
    };

    #[test]
    fn reads_a_page() {
        assert_eq!(PAGE.parse(), Ok(STATUS));
    }

    #[test]
    fn tolerates_any_whitespace() {
        let page = PAGE.replace(' ', " \t ").replace('\n', "\r\n\r\n");

        assert_eq!(page.parse(), Ok(STATUS));
    }

    #[test]
    fn rejects_anything_else() {
        for page in [
            String::new(),
            "<html><body>Welcome to nginx!</body></html>".to_string(),
            "\u{1b}]0;x\u{7}".to_string(),
            PAGE.replace("Waiting: 106", ""),
            PAGE.replace("Writing", "writing"),
            PAGE.replace("requests", "requests request_time"),
            PAGE.replace("291", "-1"),
            PAGE.replace("291", "many"),
            PAGE.replace("291", "2.5"),
            PAGE.replace("291", "18446744073709551616"),
            format!("{PAGE} extra"),
        ] {
            assert_eq!(
                page.parse::<Status>(),
                Err("not a stub_status page"),
                "{page}"
            );
        }
    }

    #[test]
    fn computes_dropped_connections() {
        let more_handled = Status {
            handled: STATUS.accepts + 1,
            ..STATUS
        };

        assert_eq!(STATUS.dropped(), 8);
        assert_eq!(more_handled.dropped(), 0);
    }

    #[test]
    fn computes_requests_per_connection() {
        let busy = Status {
            handled: 4,
            requests: 10,
            ..STATUS
        };
        let unused = Status {
            handled: 0,
            ..STATUS
        };

        assert_eq!(busy.requests_per_connection(), Some(2.5));
        assert_eq!(unused.requests_per_connection(), None);
    }
}
