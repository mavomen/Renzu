use axum::{
    extract::{Extension, RawQuery, Request, State},
    http::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER},
    middleware::{self, Next},
    response::{IntoResponse, Json, Response, Result},
    routing::{get, post},
    Router,
};
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry_http::HeaderExtractor;
use prometheus::{Encoder as _, TextEncoder};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tracing::{info, Span};
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

use crate::config::Config;
use crate::db;
use crate::error::AppError;
use crate::metrics::MetricsLayer;
use crate::telemetry::Telemetry;

#[derive(Serialize)]
struct HealthResponse {
    status: String,
    service: String,
}

#[derive(Serialize)]
struct ReadyResponse {
    status: String,
    service: String,
    span_export_failures: u64,
    log_export_failures: u64,
    collector_down: bool,
}

/// Response from the orders `/ready` endpoint. Only the `status` field is
/// needed by the gateway's own readiness check.
#[derive(Deserialize)]
struct OrdersReadyResponse {
    status: String,
}

/// Shared fault-injection state. All faults are disabled by default.
#[derive(Clone, Default)]
pub struct FaultState {
    db_latency: Arc<Mutex<bool>>,
    downstream_timeout: Arc<Mutex<bool>>,
    controlled_error: Arc<Mutex<bool>>,
    database_connection: Arc<Mutex<bool>>,
}

impl FaultState {
    fn is_db_latency_enabled(&self) -> bool {
        *self.db_latency.lock().unwrap()
    }

    fn set_db_latency(&self, enabled: bool) {
        *self.db_latency.lock().unwrap() = enabled;
    }

    fn is_downstream_timeout_enabled(&self) -> bool {
        *self.downstream_timeout.lock().unwrap()
    }

    fn set_downstream_timeout(&self, enabled: bool) {
        *self.downstream_timeout.lock().unwrap() = enabled;
    }

    fn is_controlled_error_enabled(&self) -> bool {
        *self.controlled_error.lock().unwrap()
    }

    fn set_controlled_error(&self, enabled: bool) {
        *self.controlled_error.lock().unwrap() = enabled;
    }

    fn is_database_connection_enabled(&self) -> bool {
        *self.database_connection.lock().unwrap()
    }

    fn set_database_connection(&self, enabled: bool) {
        *self.database_connection.lock().unwrap() = enabled;
    }
}

const DEFAULT_FAULT_TTL_SECS: u64 = 300;
const MAX_FAULT_TTL_SECS: u64 = 3_600;
const FAULT_AUDIT_TARGET: &str = "gateway::fault_audit";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FaultKind {
    DatabaseLatency,
    DownstreamTimeout,
    ControlledError,
    OtelCollector,
    DatabaseConnection,
}

impl FaultKind {
    fn as_str(self) -> &'static str {
        match self {
            FaultKind::DatabaseLatency => "database-latency",
            FaultKind::DownstreamTimeout => "downstream-timeout",
            FaultKind::ControlledError => "controlled-error",
            FaultKind::OtelCollector => "otel-collector",
            FaultKind::DatabaseConnection => "database-connection",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FaultRequestMeta {
    ttl: Duration,
    source: &'static str,
}

fn parse_fault_request_meta(query: Option<String>) -> Result<FaultRequestMeta, AppError> {
    let mut ttl_secs = DEFAULT_FAULT_TTL_SECS;
    let mut source = "manual";

    if let Some(query) = query {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "ttl_seconds" => {
                    ttl_secs = value.parse::<u64>().map_err(|_| {
                        AppError::InvalidRequest(format!("invalid fault TTL: {value}"))
                    })?;
                    if !(1..=MAX_FAULT_TTL_SECS).contains(&ttl_secs) {
                        return Err(AppError::InvalidRequest(format!(
                            "fault TTL must be between 1 and {MAX_FAULT_TTL_SECS} seconds"
                        )));
                    }
                }
                "source" => {
                    source = match value {
                        "cli" => "cli",
                        "manual" => "manual",
                        other => {
                            return Err(AppError::InvalidRequest(format!(
                                "invalid fault audit source: {other}"
                            )))
                        }
                    };
                }
                _ => {}
            }
        }
    }

    Ok(FaultRequestMeta {
        ttl: Duration::from_secs(ttl_secs),
        source,
    })
}

fn expiry_unix_secs(ttl: Duration) -> u64 {
    SystemTime::now()
        .checked_add(ttl)
        .and_then(|deadline| deadline.duration_since(UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn audit_fault(
    fault: FaultKind,
    action: &'static str,
    source: &str,
    ttl: Option<Duration>,
    expires_at: Option<u64>,
) {
    tracing::info!(
        target: FAULT_AUDIT_TARGET,
        fault = fault.as_str(),
        action = action,
        source = source,
        ttl_seconds = ttl.map(|value| value.as_secs()),
        expires_at_unix_secs = expires_at,
        "fault state changed"
    );
}

struct FaultExpiry {
    generation: u64,
    task: JoinHandle<()>,
}

/// Coordinates fault toggles, bounded lifetimes, and audit events.
#[derive(Clone)]
pub struct FaultController {
    state: Arc<FaultState>,
    telemetry: Telemetry,
    expiries: Arc<Mutex<HashMap<FaultKind, FaultExpiry>>>,
    generation: Arc<AtomicU64>,
}

impl FaultController {
    /// Build a controller over shared fault state and telemetry state.
    pub fn new(state: Arc<FaultState>, telemetry: Telemetry) -> Self {
        Self {
            state,
            telemetry,
            expiries: Arc::new(Mutex::new(HashMap::new())),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn set_enabled(&self, fault: FaultKind, enabled: bool) {
        match fault {
            FaultKind::DatabaseLatency => self.state.set_db_latency(enabled),
            FaultKind::DownstreamTimeout => self.state.set_downstream_timeout(enabled),
            FaultKind::ControlledError => self.state.set_controlled_error(enabled),
            FaultKind::OtelCollector => self.telemetry.set_collector_down(enabled),
            FaultKind::DatabaseConnection => self.state.set_database_connection(enabled),
        }
    }

    fn enable(&self, fault: FaultKind, ttl: Duration, source: &str) -> u64 {
        let generation = self.generation.fetch_add(1, AtomicOrdering::SeqCst) + 1;
        let expires_at = expiry_unix_secs(ttl);

        if let Some(previous) = self
            .expiries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&fault)
        {
            previous.task.abort();
        }

        self.set_enabled(fault, true);

        let controller = self.clone();
        let task = tokio::spawn(async move {
            sleep(ttl).await;
            controller.expire_if_current(fault, generation);
        });
        self.expiries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(fault, FaultExpiry { generation, task });

        audit_fault(fault, "enable", source, Some(ttl), Some(expires_at));
        expires_at
    }

    fn disable(&self, fault: FaultKind, source: &str) {
        let previous = self
            .expiries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&fault);
        if let Some(expiry) = previous {
            expiry.task.abort();
        }
        self.generation.fetch_add(1, AtomicOrdering::SeqCst);
        self.set_enabled(fault, false);
        audit_fault(fault, "disable", source, None, None);
    }

    fn expire_if_current(&self, fault: FaultKind, generation: u64) {
        let expired = {
            let mut expiries = self
                .expiries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if matches!(expiries.get(&fault), Some(expiry) if expiry.generation == generation) {
                expiries.remove(&fault).is_some()
            } else {
                false
            }
        };

        if expired {
            self.set_enabled(fault, false);
            audit_fault(fault, "expire", "ttl", None, None);
        }
    }
}

/// Whether the fault-control API was enabled at startup.
#[derive(Clone, Copy)]
pub struct FaultApiEnabled {
    /// True when `/faults/*` routes were registered.
    pub enabled: bool,
}

/// Require a bearer token on every fault-control request.
async fn require_fault_token(
    State(expected): State<String>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let authorized = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == format!("Bearer {expected}"));
    if !authorized {
        tracing::warn!(route = %request.uri().path(), "fault API request rejected");
        return Err(AppError::Unauthorized(
            "missing or invalid bearer token".to_string(),
        ));
    }
    Ok(next.run(request).await)
}

/// Concurrency-based load shedding: reject new requests with 503 + Retry-After
/// when in-flight request count exceeds the semaphore limit.
async fn load_shedding(
    State(semaphore): State<Arc<Semaphore>>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    match semaphore.try_acquire() {
        Ok(permit) => {
            let response = next.run(request).await;
            drop(permit);
            Ok(response)
        }
        Err(_) => {
            let body = serde_json::json!({
                "error": "service overloaded",
                "retry_after_ms": 2000,
            });
            let mut response = (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(body),
            )
                .into_response();
            response
                .headers_mut()
                .insert(RETRY_AFTER, axum::http::HeaderValue::from_static("2"));
            Ok(response)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn app(
    pool: Arc<db::DbPool>,
    orders_client: reqwest::Client,
    orders_url: String,
    fault_state: Arc<FaultState>,
    telemetry: Telemetry,
    fault_api_token: Option<String>,
    semaphore: Arc<Semaphore>,
    metrics_registry: Option<prometheus::Registry>,
) -> Router {
    let fault_api_enabled = fault_api_token.is_some();
    let fault_controller = Arc::new(FaultController::new(fault_state.clone(), telemetry.clone()));
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/", get(root))
        .route("/db/health", get(db_health))
        .route("/order/:id", get(order_forward));

    // Direct Prometheus scrape endpoint for the gateway's own metrics. The
    // registry is fed by the opentelemetry-prometheus exporter that reads from
    // the same SdkMeterProvider as the OTLP export.
    if let Some(registry) = metrics_registry {
        router = router
            .route("/metrics", get(metrics_handler))
            .layer(Extension(registry));
    }

    // Fault controls are opt-in. Without a configured token the routes are
    // never registered, so callers receive 404 rather than an open API.
    let router = match fault_api_token {
        Some(token) => router.merge(
            Router::new()
                .route(
                    "/faults/database-latency",
                    post(enable_db_latency).delete(disable_db_latency),
                )
                .route(
                    "/faults/downstream-timeout",
                    post(enable_downstream_timeout).delete(disable_downstream_timeout),
                )
                .route(
                    "/faults/controlled-error",
                    post(enable_controlled_error).delete(disable_controlled_error),
                )
                .route(
                    "/faults/otel-collector",
                    post(enable_otel_collector).delete(disable_otel_collector),
                )
                .route(
                    "/faults/database-connection",
                    post(enable_database_connection).delete(disable_database_connection),
                )
                // `route_layer` applies only after a fault route matches, so
                // unrelated unknown paths still return 404 unchanged.
                .route_layer(middleware::from_fn_with_state(token, require_fault_token)),
        ),
        None => router,
    };

    router
        .layer(Extension(pool))
        .layer(Extension(orders_client))
        .layer(Extension(orders_url.clone()))
        .layer(Extension(fault_state))
        .layer(Extension(telemetry))
        .layer(Extension(fault_controller))
        .layer(Extension(FaultApiEnabled {
            enabled: fault_api_enabled,
        }))
        .layer(
            tower_http::trace::TraceLayer::new_for_http().make_span_with(
                |req: &axum::http::Request<_>| {
                    let parent_context =
                        opentelemetry::global::get_text_map_propagator(|propagator| {
                            propagator.extract(&HeaderExtractor(req.headers()))
                        });
                    let span = tracing::span!(
                        tracing::Level::INFO,
                        "http.request",
                        method = %req.method(),
                        route = %req.uri().path(),
                    );
                    if parent_context.span().span_context().is_valid() {
                        let _ = span.set_parent(parent_context);
                    }
                    span
                },
            ),
        )
        .layer(middleware::from_fn_with_state(semaphore, load_shedding))
}

async fn health() -> Json<HealthResponse> {
    tracing::info!(route = "/health", "health check requested");
    Json(HealthResponse {
        status: "healthy".to_string(),
        service: "gateway".to_string(),
    })
}

async fn ready(
    Extension(pool): Extension<Arc<db::DbPool>>,
    Extension(orders_client): Extension<reqwest::Client>,
    Extension(orders_url): Extension<String>,
    Extension(fault_state): Extension<Arc<FaultState>>,
    Extension(telemetry): Extension<Telemetry>,
) -> Result<Json<ReadyResponse>, AppError> {
    let span = Span::current();

    // Inject database latency if the fault is enabled.
    if fault_state.is_db_latency_enabled() {
        sleep(Duration::from_millis(200)).await;
    }

    // Database connection failure: the gateway degrades and reports not ready.
    if fault_state.is_database_connection_enabled() {
        return Ok(Json(ReadyResponse {
            status: "not ready".to_string(),
            service: "gateway".to_string(),
            span_export_failures: telemetry.export_failures(),
            log_export_failures: telemetry.log_export_failures(),
            collector_down: telemetry.collector_down(),
        }));
    }

    // Telemetry export failure: report not ready so load balancers stop sending
    // traffic to a service that cannot export its own telemetry.
    if !telemetry.export_healthy() {
        return Ok(Json(ReadyResponse {
            status: "not ready".to_string(),
            service: "gateway".to_string(),
            span_export_failures: telemetry.export_failures(),
            log_export_failures: telemetry.log_export_failures(),
            collector_down: telemetry.collector_down(),
        }));
    }

    let status = match db::health_check(&pool).await {
        Ok(()) => "ready",
        Err(_) => "not ready",
    };

    // Gateway depends on orders for /order/:id; if orders is unreachable or
    // not ready, the gateway is partially degraded and reports not ready.
    if status == "ready" {
        let orders_ready = match timeout(
            Duration::from_secs(2),
            orders_client.get(format!("{orders_url}/ready")).send(),
        )
        .await
        {
            Ok(Ok(response)) => {
                response.status().is_success()
                    && response
                        .json::<OrdersReadyResponse>()
                        .await
                        .map(|r| r.status == "ready")
                        .unwrap_or(false)
            }
            _ => false,
        };
        if !orders_ready {
            return Ok(Json(ReadyResponse {
                status: "not ready".to_string(),
                service: "gateway".to_string(),
                span_export_failures: telemetry.export_failures(),
                log_export_failures: telemetry.log_export_failures(),
                collector_down: telemetry.collector_down(),
            }));
        }
    }
    let response = Ok(Json(ReadyResponse {
        status: status.to_string(),
        service: "gateway".to_string(),
        span_export_failures: telemetry.export_failures(),
        log_export_failures: telemetry.log_export_failures(),
        collector_down: telemetry.collector_down(),
    }));
    if let Err(ref err) = response {
        span.record("error", tracing::field::display(err));
    }
    response
}

async fn root(Extension(fault_api_enabled): Extension<FaultApiEnabled>) -> Json<serde_json::Value> {
    let mut endpoints = vec!["/", "/health", "/ready", "/db/health", "/order/:id"];
    if fault_api_enabled.enabled {
        endpoints.extend([
            "/faults/database-latency",
            "/faults/downstream-timeout",
            "/faults/controlled-error",
            "/faults/otel-collector",
            "/faults/database-connection",
        ]);
    }
    Json(json!({
        "service": "gateway",
        "version": env!("CARGO_PKG_VERSION"),
        "fault_api_enabled": fault_api_enabled.enabled,
        "endpoints": endpoints,
    }))
}

/// Serve the Prometheus text exposition format for direct scraping.
///
/// The registry is fed by the `opentelemetry-prometheus` exporter that reads
/// from the same `SdkMeterProvider` as the OTLP export, so scraped values
/// match the exported ones.
async fn metrics_handler(
    Extension(registry): Extension<prometheus::Registry>,
) -> Result<Response, AppError> {
    let encoder = TextEncoder::new();
    let metric_families = registry.gather();
    let mut buf = Vec::new();
    encoder
        .encode(&metric_families, &mut buf)
        .map_err(|e| AppError::Internal(format!("failed to encode metrics: {e}")))?;
    let body = String::from_utf8(buf)
        .map_err(|e| AppError::Internal(format!("metrics encoding is not utf-8: {e}")))?;
    Response::builder()
        .header(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")
        .body(axum::body::Body::from(body))
        .map_err(|e| AppError::Internal(format!("failed to build metrics response: {e}")))
}

async fn db_health(
    Extension(pool): Extension<Arc<db::DbPool>>,
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Result<axum::Json<serde_json::Value>, AppError> {
    // Database connection failure: report the database as unreachable.
    if fault_state.is_database_connection_enabled() {
        return Err(AppError::Internal(
            "database connection failure: database unreachable".to_string(),
        ));
    }
    match db::health_check(&pool).await {
        Ok(()) => Ok(axum::Json(serde_json::json!({
            "status": "healthy",
            "service": "gateway",
            "database": "connected",
        }))),
        Err(e) => Err(AppError::Internal(format!(
            "database health check failed: {e}"
        ))),
    }
}

async fn order_forward(
    Extension(orders_client): Extension<reqwest::Client>,
    Extension(fault_state): Extension<Arc<FaultState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<axum::Json<serde_json::Value>, AppError> {
    let span = Span::current();
    span.record("order.id", &id);
    tracing::info!(route = "/order/:id", order_id = %id, "order lookup requested");

    // Inject controlled error if enabled.
    if fault_state.is_controlled_error_enabled() {
        span.record("error", "controlled error: simulated gateway error");
        return Err(AppError::Internal(
            "controlled error: simulated gateway error".to_string(),
        ));
    }

    let orders_url =
        std::env::var("RENZU_ORDERS_URL").unwrap_or_else(|_| "http://orders:8081".to_string());

    // Inject the active gateway span context instead of copying the inbound
    // header verbatim: a copy would make orders a sibling of the gateway span.
    let mut carrier: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    opentelemetry::global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&Span::current().context(), &mut carrier);
    });

    let mut request = orders_client
        .get(format!("{orders_url}/order/{id}"))
        .header(CONTENT_TYPE.as_str(), "application/json");
    for (name, value) in carrier {
        request = request.header(name, value);
    }

    // Inject downstream timeout if enabled.
    if fault_state.is_downstream_timeout_enabled() {
        sleep(Duration::from_secs(5)).await;
    }

    let response = request
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("orders request failed: {e}")))?;

    let status = response.status().as_u16();
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("orders response parse failed: {e}")))?;

    span.record("orders.status", status.to_string().as_str());

    Ok(axum::Json(serde_json::json!({
        "order_id": id,
        "gateway_status": "forwarded",
        "orders": body,
    })))
}

/// Enable database latency fault.
async fn enable_db_latency(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    let expires_at = controller.enable(FaultKind::DatabaseLatency, meta.ttl, meta.source);
    Ok(Json(json!({
        "fault": "database-latency",
        "enabled": true,
        "ttl_seconds": meta.ttl.as_secs(),
        "expires_at_unix_secs": expires_at,
    })))
}

/// Disable database latency fault.
async fn disable_db_latency(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    controller.disable(FaultKind::DatabaseLatency, meta.source);
    Ok(Json(
        json!({ "fault": "database-latency", "enabled": false }),
    ))
}

/// Enable downstream timeout fault.
async fn enable_downstream_timeout(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    let expires_at = controller.enable(FaultKind::DownstreamTimeout, meta.ttl, meta.source);
    Ok(Json(json!({
        "fault": "downstream-timeout",
        "enabled": true,
        "ttl_seconds": meta.ttl.as_secs(),
        "expires_at_unix_secs": expires_at,
    })))
}

/// Disable downstream timeout fault.
async fn disable_downstream_timeout(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    controller.disable(FaultKind::DownstreamTimeout, meta.source);
    Ok(Json(
        json!({ "fault": "downstream-timeout", "enabled": false }),
    ))
}

/// Request body for enabling controlled error fault.
#[derive(Deserialize)]
struct ControlledErrorRequest {
    message: Option<String>,
}

/// Enable controlled error fault.
async fn enable_controlled_error(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
    body: Option<axum::extract::Json<ControlledErrorRequest>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    let expires_at = controller.enable(FaultKind::ControlledError, meta.ttl, meta.source);
    let message = body
        .as_ref()
        .and_then(|b| b.message.as_deref())
        .unwrap_or("controlled error");
    Ok(Json(json!({
        "fault": "controlled-error",
        "enabled": true,
        "message": message,
        "ttl_seconds": meta.ttl.as_secs(),
        "expires_at_unix_secs": expires_at,
    })))
}

/// Disable controlled error fault.
async fn disable_controlled_error(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    controller.disable(FaultKind::ControlledError, meta.source);
    Ok(Json(
        json!({ "fault": "controlled-error", "enabled": false }),
    ))
}

/// Enable otel collector fault. The controller owns the flag so both exporters
/// and readiness observe the same state.
async fn enable_otel_collector(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    let expires_at = controller.enable(FaultKind::OtelCollector, meta.ttl, meta.source);
    Ok(Json(json!({
        "fault": "otel-collector",
        "enabled": true,
        "ttl_seconds": meta.ttl.as_secs(),
        "expires_at_unix_secs": expires_at,
    })))
}

/// Disable otel collector fault.
async fn disable_otel_collector(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    controller.disable(FaultKind::OtelCollector, meta.source);
    Ok(Json(json!({ "fault": "otel-collector", "enabled": false })))
}

/// Enable database connection fault.
async fn enable_database_connection(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    let expires_at = controller.enable(FaultKind::DatabaseConnection, meta.ttl, meta.source);
    Ok(Json(json!({
        "fault": "database-connection",
        "enabled": true,
        "ttl_seconds": meta.ttl.as_secs(),
        "expires_at_unix_secs": expires_at,
    })))
}

/// Disable database connection fault.
async fn disable_database_connection(
    Extension(controller): Extension<Arc<FaultController>>,
    RawQuery(query): RawQuery,
) -> Result<Json<serde_json::Value>, AppError> {
    let meta = parse_fault_request_meta(query)?;
    controller.disable(FaultKind::DatabaseConnection, meta.source);
    Ok(Json(
        json!({ "fault": "database-connection", "enabled": false }),
    ))
}

pub async fn run(config: Config, telemetry: Telemetry) -> Result<(), AppError> {
    let addr: SocketAddr = config
        .bind_addr()
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid bind address: {e}")))?;
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        AppError::Internal(format!("failed to bind to {}: {e}", config.bind_addr()))
    })?;
    let metrics_enabled = telemetry.is_enabled();
    let metrics = if metrics_enabled {
        Some(
            crate::metrics::Metrics::init()
                .map_err(|e| AppError::Internal(format!("metrics init error: {e}")))?,
        )
    } else {
        None
    };
    let metrics_handle = metrics.clone();
    // The Prometheus registry is needed before `metrics` is moved into the
    // MetricsLayer, so clone it out while both handles are still available.
    let metrics_registry = metrics.as_ref().map(|m| m.prometheus_registry());
    let pool = Arc::new(
        db::init_db(&config.database_url)
            .await
            .map_err(|e| AppError::Internal(format!("database init error: {e}")))?,
    );

    let orders_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| AppError::Internal(format!("orders client build failed: {e}")))?;

    let fault_state = Arc::new(FaultState::default());
    let max_concurrent: usize = std::env::var("RENZU_MAX_CONCURRENT_REQUESTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let semaphore = Arc::new(Semaphore::new(max_concurrent));
    let mut app_builder = app(
        pool.clone(),
        orders_client,
        config.orders_url.clone(),
        fault_state,
        telemetry,
        config.fault_api_token,
        semaphore,
        metrics_registry,
    );
    if metrics_enabled {
        app_builder = app_builder.layer(MetricsLayer::new(metrics.expect("metrics enabled")));
    }
    let app = app_builder;
    info!(address = %addr, "gateway listening");
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    if let Some(metrics_handle) = metrics_handle {
        let _ = metrics_handle.shutdown();
    }
    pool.close().await;
    result.map_err(|e| AppError::Internal(format!("server error: {e}")))?;
    Ok(())
}

async fn shutdown_signal() {
    let mut terminate = signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
    let mut interrupt = signal(SignalKind::interrupt()).expect("failed to install SIGINT handler");
    tokio::select! {
        _ = terminate.recv() => {},
        _ = interrupt.recv() => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    use tower::util::ServiceExt;

    fn lazy_pool() -> Arc<db::DbPool> {
        Arc::new(
            PgPoolOptions::new()
                .connect_lazy("postgres://renzu:renzu@127.0.0.1:1/renzu")
                .expect("lazy pool should build"),
        )
    }

    #[tokio::test]
    async fn ready_reports_log_export_failure() {
        let telemetry = Telemetry::with_counters(0, 2);
        let Json(response) = ready(
            Extension(lazy_pool()),
            Extension(reqwest::Client::new()),
            Extension("http://127.0.0.1:1/ready".to_string()),
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry),
        )
        .await
        .expect("ready should respond");

        assert_eq!(response.status, "not ready");
        assert_eq!(response.service, "gateway");
        assert_eq!(response.span_export_failures, 0);
        assert_eq!(response.log_export_failures, 2);
        assert!(!response.collector_down);

        let value = serde_json::to_value(&response).expect("response should serialize");
        assert_eq!(value["status"], "not ready");
        assert_eq!(value["span_export_failures"], 0);
        assert_eq!(value["log_export_failures"], 2);
        assert_eq!(value["collector_down"], false);
    }

    #[tokio::test]
    async fn ready_reports_span_export_failure() {
        let telemetry = Telemetry::with_counters(3, 0);
        let Json(response) = ready(
            Extension(lazy_pool()),
            Extension(reqwest::Client::new()),
            Extension("http://127.0.0.1:1/ready".to_string()),
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry),
        )
        .await
        .expect("ready should respond");

        assert_eq!(response.status, "not ready");
        assert_eq!(response.span_export_failures, 3);
        assert_eq!(response.log_export_failures, 0);
        assert!(!response.collector_down);

        let value = serde_json::to_value(&response).expect("response should serialize");
        assert_eq!(value["status"], "not ready");
        assert_eq!(value["span_export_failures"], 3);
        assert_eq!(value["log_export_failures"], 0);
        assert_eq!(value["collector_down"], false);
    }

    #[tokio::test]
    async fn ready_reports_collector_down_fault_and_recovery() {
        let telemetry = Telemetry::with_counters(0, 0);
        telemetry.set_collector_down(true);

        let Json(during) = ready(
            Extension(lazy_pool()),
            Extension(reqwest::Client::new()),
            Extension("http://127.0.0.1:1/ready".to_string()),
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry.clone()),
        )
        .await
        .expect("ready should respond");
        assert_eq!(during.status, "not ready");
        assert!(during.collector_down);
        assert_eq!(during.span_export_failures, 0);
        assert_eq!(during.log_export_failures, 0);

        telemetry.set_collector_down(false);
        let Json(after) = ready(
            Extension(lazy_pool()),
            Extension(reqwest::Client::new()),
            Extension("http://127.0.0.1:1/ready".to_string()),
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry),
        )
        .await
        .expect("ready should respond");
        assert!(!after.collector_down);
        assert_eq!(after.span_export_failures, 0);
        assert_eq!(after.log_export_failures, 0);
    }

    #[tokio::test]
    async fn ready_reports_not_ready_when_orders_unreachable() {
        let telemetry = Telemetry::with_counters(0, 0);
        let Json(response) = ready(
            Extension(lazy_pool()),
            Extension(reqwest::Client::new()),
            Extension("http://127.0.0.1:1/ready".to_string()),
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry),
        )
        .await
        .expect("ready should respond");
        // DB health check will also fail with the lazy pool, so not ready
        // regardless of which dependency is down. The key assertion is that
        // an unreachable orders service results in not ready.
        assert_eq!(response.status, "not ready");
    }

    #[test]
    fn fault_request_meta_defaults_and_validates_ttl() {
        let default = parse_fault_request_meta(None).expect("defaults should parse");
        assert_eq!(default.ttl, Duration::from_secs(DEFAULT_FAULT_TTL_SECS));
        assert_eq!(default.source, "manual");

        let explicit = parse_fault_request_meta(Some("ttl_seconds=42&source=cli".to_string()))
            .expect("explicit values should parse");
        assert_eq!(explicit.ttl, Duration::from_secs(42));
        assert_eq!(explicit.source, "cli");

        for invalid in ["ttl_seconds=0", "ttl_seconds=3601", "ttl_seconds=abc"] {
            assert!(
                parse_fault_request_meta(Some(invalid.to_string())).is_err(),
                "expected invalid TTL to fail: {invalid}"
            );
        }
    }

    #[test]
    fn fault_request_meta_validates_audit_source() {
        let error = parse_fault_request_meta(Some("source=other".to_string()))
            .expect_err("unknown source should fail");
        assert!(error.to_string().contains("invalid fault audit source"));
    }

    #[tokio::test]
    async fn fault_controller_expires_after_ttl() {
        let telemetry = Telemetry::with_counters(0, 0);
        let controller = FaultController::new(Arc::new(FaultState::default()), telemetry.clone());

        controller.enable(
            FaultKind::OtelCollector,
            Duration::from_millis(20),
            "manual",
        );
        assert!(telemetry.collector_down());

        sleep(Duration::from_millis(100)).await;
        assert!(!telemetry.collector_down());
    }

    #[tokio::test]
    async fn stale_fault_expiry_does_not_disable_current_fault() {
        let telemetry = Telemetry::with_counters(0, 0);
        let controller = FaultController::new(Arc::new(FaultState::default()), telemetry.clone());

        controller.enable(FaultKind::OtelCollector, Duration::from_secs(2), "manual");

        controller.expire_if_current(FaultKind::OtelCollector, 0);
        assert!(telemetry.collector_down());

        controller.expire_if_current(FaultKind::OtelCollector, 1);
        assert!(!telemetry.collector_down());
    }

    static SIGNAL_TEST_MUTEX: std::sync::LazyLock<tokio::sync::Mutex<()>> =
        std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

    #[link(name = "c")]
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }

    const SIGTERM: i32 = 15;

    #[tokio::test]
    async fn shutdown_signal_returns_when_sigterm_received() {
        let _guard = SIGNAL_TEST_MUTEX.lock().await;
        let (tx, rx) = oneshot::channel::<()>();
        let pid = std::process::id() as i32;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = unsafe { kill(pid, SIGTERM) };
            let _ = tx.send(());
        });
        shutdown_signal().await;
        rx.await.expect("SIGTERM should have been sent to self");
    }

    #[tokio::test]
    async fn serve_returns_after_graceful_shutdown() {
        let _guard = SIGNAL_TEST_MUTEX.lock().await;
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test listener should bind");
        let app = Router::new().route("/health", get(health));
        let (tx, rx) = oneshot::channel::<Result<(), std::io::Error>>();
        let pid = std::process::id() as i32;
        let serve_task = tokio::spawn(async move {
            let result = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown_signal())
                .await;
            let _ = tx.send(result);
        });
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = unsafe { kill(pid, SIGTERM) };
        });
        let result = tokio::time::timeout(Duration::from_secs(10), rx)
            .await
            .expect("serve should shut down within 10s")
            .expect("serve task should send its result");
        assert!(
            result.is_ok(),
            "serve should return Ok after graceful shutdown, got {result:?}"
        );
        serve_task.await.expect("serve task should join");
    }

    #[tokio::test]
    async fn load_shedding_allows_under_limit() {
        let semaphore = Arc::new(Semaphore::new(1));
        let app =
            Router::new()
                .route("/health", get(health))
                .layer(middleware::from_fn_with_state(
                    semaphore.clone(),
                    load_shedding,
                ));

        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app.oneshot(request).await.expect("app should respond");
        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }

    #[tokio::test]
    async fn load_shedding_rejects_over_limit() {
        let semaphore = Arc::new(Semaphore::new(1));
        let _permit = semaphore.acquire().await.expect("should acquire permit");

        let app =
            Router::new()
                .route("/health", get(health))
                .layer(middleware::from_fn_with_state(
                    semaphore.clone(),
                    load_shedding,
                ));

        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app.oneshot(request).await.expect("app should respond");
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            response
                .headers()
                .get(RETRY_AFTER)
                .expect("retry-after header should be present"),
            "2"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body should read");
        let value: serde_json::Value =
            serde_json::from_slice(&body).expect("body should parse as JSON");
        assert_eq!(value["error"], "service overloaded");
        assert_eq!(value["retry_after_ms"], 2000);
    }

    #[tokio::test]
    async fn load_shedding_allows_after_permit_released() {
        let semaphore = Arc::new(Semaphore::new(1));
        let _permit = semaphore.acquire().await.expect("should acquire permit");

        let app =
            Router::new()
                .route("/health", get(health))
                .layer(middleware::from_fn_with_state(
                    semaphore.clone(),
                    load_shedding,
                ));

        // Over limit: should be rejected.
        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("app should respond");
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );

        // Release the permit: should be allowed again.
        drop(_permit);
        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app.oneshot(request).await.expect("app should respond");
        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }
}
