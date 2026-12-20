//! Operator liveness, Kubernetes readiness and bounded-cardinality Prometheus metrics.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use axum::{
    Router,
    extract::State,
    http::{StatusCode, header},
    routing::get,
};

/// Per-process observations for the controller and Lease loop.
pub struct Monitor {
    started: Instant,
    heartbeat: AtomicU64,
    contact: AtomicU64,
    leader: AtomicBool,
    wins: AtomicU64,
    lease_errors: AtomicU64,
    pub(crate) reconciled: AtomicU64,
    pub(crate) failed: AtomicU64,
    pub(crate) finalized: AtomicU64,
    pub(crate) watch_errors: AtomicU64,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            heartbeat: AtomicU64::new(0),
            contact: AtomicU64::new(0),
            leader: AtomicBool::new(false),
            wins: AtomicU64::new(0),
            lease_errors: AtomicU64::new(0),
            reconciled: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            finalized: AtomicU64::new(0),
            watch_errors: AtomicU64::new(0),
        }
    }
}

impl Monitor {
    fn now(&self) -> u64 {
        self.started.elapsed().as_secs() + 1
    }
    fn recent(&self, stamp: &AtomicU64, limit: Duration) -> bool {
        let time = stamp.load(Relaxed);
        time != 0 && self.now().saturating_sub(time) < limit.as_secs()
    }
    pub(crate) fn update(&self, role: Option<bool>) {
        self.heartbeat.store(self.now(), Relaxed);
        if role.is_none() {
            self.lease_errors.fetch_add(1, Relaxed);
        }
        self.contact
            .store(role.map(|_| self.now()).unwrap_or_default(), Relaxed);
        let leader = role.unwrap_or(false);
        if !self.leader.swap(leader, Relaxed) && leader {
            self.wins.fetch_add(1, Relaxed);
        }
    }
    fn ready(&self) -> bool {
        self.recent(&self.contact, Duration::from_secs(10))
    }
    fn render(&self) -> String {
        use std::fmt::Write;
        let mut body = String::new();
        let mut metric = |name: &str, kind: &str, value: u64| {
            let _ = writeln!(
                body,
                "# TYPE suyori_operator_{name} {kind}\nsuyori_operator_{name} {value}"
            );
        };
        metric(
            "leader",
            "gauge",
            u64::from(self.leader.load(Relaxed) && self.ready()),
        );
        metric("ready", "gauge", u64::from(self.ready()));
        for (name, value) in [
            ("leadership_acquisitions_total", &self.wins),
            ("lease_errors_total", &self.lease_errors),
            ("reconciliations_total", &self.reconciled),
            ("reconcile_errors_total", &self.failed),
            ("finalizations_total", &self.finalized),
            ("watch_errors_total", &self.watch_errors),
        ] {
            metric(name, "counter", value.load(Relaxed));
        }
        body
    }
}

fn code(ok: bool) -> StatusCode {
    if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

/// Build a read-only monitoring service, independent of workload traffic.
pub fn router(monitor: Arc<Monitor>) -> Router {
    Router::new()
        .route(
            "/healthz",
            get(|State(m): State<Arc<Monitor>>| async move {
                code(m.recent(&m.heartbeat, Duration::from_secs(30)))
            }),
        )
        .route(
            "/readyz",
            get(|State(m): State<Arc<Monitor>>| async move { code(m.ready()) }),
        )
        .route(
            "/metrics",
            get(|State(m): State<Arc<Monitor>>| async move {
                (
                    [(
                        header::CONTENT_TYPE,
                        "text/plain; version=0.0.4; charset=utf-8",
                    )],
                    m.render(),
                )
            }),
        )
        .with_state(monitor)
}
