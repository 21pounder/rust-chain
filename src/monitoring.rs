use std::{sync::Arc, time::Instant};

use axum::{
    Json, Router,
    extract::{MatchedPath, Request, State},
    http::{
        HeaderValue, StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE},
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use prometheus::{
    Encoder, HistogramVec, IntCounterVec, IntGauge, Registry, TextEncoder,
    register_histogram_vec_with_registry, register_int_counter_vec_with_registry,
    register_int_gauge_with_registry,
};
use serde_json::json;

use crate::counter::Counter;

#[derive(Debug)]
pub(crate) struct Metrics {
    registry: Registry,
    requests: IntCounterVec,
    duration: HistogramVec,
    in_flight: IntGauge,
    attempts: IntCounterVec,
    cache: IntCounterVec,
}

impl Metrics {
    pub(crate) fn new() -> Arc<Self> {
        // A private registry keeps multiple routers in the same process independent.
        let registry = Registry::new();
        Arc::new(Self {
            requests: register_int_counter_vec_with_registry!(
                "rust_chain_http_requests_total",
                "Completed API requests by route template and HTTP status.",
                &["route", "status"],
                registry
            )
            .unwrap(),
            duration: register_histogram_vec_with_registry!(
                "rust_chain_http_request_duration_seconds",
                "API response latency in seconds, including cache and failover.",
                &["route"],
                registry
            )
            .unwrap(),
            in_flight: register_int_gauge_with_registry!(
                "rust_chain_http_requests_in_flight",
                "API requests currently being processed.",
                registry
            )
            .unwrap(),
            attempts: register_int_counter_vec_with_registry!(
                "rust_chain_rpc_attempts_total",
                "RPC attempts by configured chain, one-based endpoint index and outcome.",
                &["chain", "endpoint", "outcome"],
                registry
            )
            .unwrap(),
            cache: register_int_counter_vec_with_registry!(
                "rust_chain_cache_events_total",
                "Redis cache events by configured chain and event type.",
                &["chain", "event"],
                registry
            )
            .unwrap(),
            registry,
        })
    }

    pub(crate) fn for_chain(self: &Arc<Self>, chain: &str) -> Arc<ChainMetrics> {
        Arc::new(ChainMetrics {
            name: chain.to_owned(),
            metrics: self.clone(),
        })
    }
}

#[derive(Debug)]
pub(crate) struct ChainMetrics {
    name: String,
    metrics: Arc<Metrics>,
}

impl ChainMetrics {
    pub(crate) fn attempt(&self, endpoint: usize, outcome: &str) {
        self.metrics
            .attempts
            .with_label_values(&[self.name.as_str(), &endpoint.to_string(), outcome])
            .inc();
    }

    pub(crate) fn cache_event(&self, event: &str) {
        self.metrics
            .cache
            .with_label_values(&[self.name.as_str(), event])
            .inc();
    }
}

pub(crate) fn attach(queries: Router, default_chain: Counter, metrics: Arc<Metrics>) -> Router {
    let probes = Router::new()
        .route("/health", get(async || Json(json!({"status": "ok"}))))
        .route("/ready", get(readiness))
        .with_state(default_chain)
        .route("/metrics", get(scrape).with_state(metrics.clone()))
        .route_layer(middleware::map_response(async |mut response: Response| {
            // A proxy must not keep serving an old readiness result after an RPC outage.
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }));
    queries
        .layer(middleware::from_fn_with_state(metrics, observe))
        .merge(probes)
}

async fn readiness(State(counter): State<Counter>) -> Response {
    match counter.probe_block_number().await {
        Ok(_) => Json(json!({"status":"ready"})).into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"status":"unavailable"})),
        )
            .into_response(),
    }
}

async fn scrape(State(metrics): State<Arc<Metrics>>) -> Response {
    let encoder = TextEncoder::new();
    match encoder.encode_to_string(&metrics.registry.gather()) {
        Ok(body) => ([(CONTENT_TYPE, encoder.format_type())], body).into_response(),
        Err(error) => {
            tracing::error!(%error, "Failed to encode Prometheus metrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

// A cancelled request can drop the middleware future before the handler returns.
struct InFlight<'a>(&'a IntGauge);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.dec();
    }
}

async fn observe(State(metrics): State<Arc<Metrics>>, request: Request, next: Next) -> Response {
    // MatchedPath contains placeholders, never the caller's addresses, hashes or chain string.
    let route = request.extensions().get::<MatchedPath>().cloned();
    let route = route.as_ref().map_or("unmatched", MatchedPath::as_str);
    let start = Instant::now();
    metrics.in_flight.inc();
    let _guard = InFlight(&metrics.in_flight);
    let response = next.run(request).await;
    metrics
        .duration
        .with_label_values(&[route])
        .observe(start.elapsed().as_secs_f64());
    metrics
        .requests
        .with_label_values(&[route, response.status().as_str()])
        .inc();
    response
}
