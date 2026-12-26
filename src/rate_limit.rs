use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header::RETRY_AFTER},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::json;

const MAX_TRACKED_PEERS: usize = 65_536;

struct Window {
    start: Instant,
    counts: HashMap<IpAddr, u32>,
    limit: u32,
}

impl Window {
    fn allow(&mut self, ip: IpAddr, now: Instant) -> bool {
        if now.duration_since(self.start) >= Duration::from_secs(1) {
            self.start = now;
            self.counts.clear();
        }
        let ip = ip.to_canonical();
        if !self.counts.contains_key(&ip) && self.counts.len() >= MAX_TRACKED_PEERS {
            return false;
        }
        let count = self.counts.entry(ip).or_default();
        if *count >= self.limit {
            return false;
        }
        *count += 1;
        true
    }
}

pub fn with_rate_limit(app: Router, per_second: u32) -> Router {
    if per_second == 0 {
        return app;
    }
    let window = Arc::new(Mutex::new(Window {
        start: Instant::now(),
        counts: HashMap::new(),
        limit: per_second,
    }));
    app.layer(middleware::from_fn_with_state(window, check_limit))
}

async fn check_limit(
    State(window): State<Arc<Mutex<Window>>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let allowed = window
        .lock()
        .expect("rate limit lock poisoned")
        .allow(peer.ip(), Instant::now());
    if !allowed {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, "1")],
            Json(json!({"code": "rate_limited", "message": "Too many requests"})),
        )
            .into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn counts_peers_independently_and_discards_old_windows() {
        let start = Instant::now();
        let mut window = Window {
            start,
            counts: HashMap::new(),
            limit: 1,
        };
        let ip = Ipv4Addr::LOCALHOST;
        assert!(window.allow(ip.into(), start));
        assert!(!window.allow(
            ip.to_ipv6_mapped().into(),
            start + Duration::from_millis(999)
        ));
        assert!(window.allow(Ipv4Addr::new(127, 0, 0, 2).into(), start));
        assert!(window.allow(ip.into(), start + Duration::from_secs(1)));
        assert_eq!(window.counts.len(), 1);
    }

    #[test]
    fn caps_distinct_peers_until_the_next_window() {
        let start = Instant::now();
        let mut window = Window {
            start,
            counts: HashMap::new(),
            limit: 1,
        };
        for address in 0..MAX_TRACKED_PEERS {
            assert!(window.allow(IpAddr::V6((address as u128).into()), start));
        }
        assert!(!window.allow(IpAddr::V6((MAX_TRACKED_PEERS as u128).into()), start));
        assert!(window.allow(
            IpAddr::V6((MAX_TRACKED_PEERS as u128).into()),
            start + Duration::from_secs(1)
        ));
        assert_eq!(window.counts.len(), 1);
    }
}
