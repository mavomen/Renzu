use axum::{
    extract::{Extension, Request, State},
    http::header::{AUTHORIZATION, CONTENT_TYPE},
    middleware::{self, Next},
    response::{Json, Response, Result},
    routing::{get, post},
    Router,
};
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry_http::HeaderExtractor;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::sleep;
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

pub fn app(
    pool: Arc<db::DbPool>,
    orders_client: reqwest::Client,
    fault_state: Arc<FaultState>,
    telemetry: Telemetry,
    fault_api_token: Option<String>,
) -> Router {
    let fault_api_enabled = fault_api_token.is_some();
    let router = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/", get(root))
        .route("/db/health", get(db_health))
        .route("/order/:id", get(order_forward));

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
        .layer(Extension(fault_state))
        .layer(Extension(telemetry))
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
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_db_latency(true);
    Json(serde_json::json!({ "fault": "database-latency", "enabled": true }))
}

/// Disable database latency fault.
async fn disable_db_latency(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_db_latency(false);
    Json(serde_json::json!({ "fault": "database-latency", "enabled": false }))
}

/// Enable downstream timeout fault.
async fn enable_downstream_timeout(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_downstream_timeout(true);
    Json(serde_json::json!({ "fault": "downstream-timeout", "enabled": true }))
}

/// Disable downstream timeout fault.
async fn disable_downstream_timeout(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_downstream_timeout(false);
    Json(serde_json::json!({ "fault": "downstream-timeout", "enabled": false }))
}

/// Request body for enabling controlled error fault.
#[derive(Deserialize)]
struct ControlledErrorRequest {
    message: Option<String>,
}

/// Enable controlled error fault.
async fn enable_controlled_error(
    Extension(fault_state): Extension<Arc<FaultState>>,
    body: Option<axum::extract::Json<ControlledErrorRequest>>,
) -> Json<serde_json::Value> {
    fault_state.set_controlled_error(true);
    let message = body
        .as_ref()
        .and_then(|b| b.message.as_deref())
        .unwrap_or("controlled error");
    Json(serde_json::json!({
        "fault": "controlled-error",
        "enabled": true,
        "message": message
    }))
}

/// Disable controlled error fault.
async fn disable_controlled_error(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_controlled_error(false);
    Json(serde_json::json!({ "fault": "controlled-error", "enabled": false }))
}

/// Enable otel collector fault. The telemetry handle owns the flag so both
/// exporters and readiness observe the same state.
async fn enable_otel_collector(
    Extension(telemetry): Extension<Telemetry>,
) -> Json<serde_json::Value> {
    telemetry.set_collector_down(true);
    Json(serde_json::json!({ "fault": "otel-collector", "enabled": true }))
}

/// Disable otel collector fault.
async fn disable_otel_collector(
    Extension(telemetry): Extension<Telemetry>,
) -> Json<serde_json::Value> {
    telemetry.set_collector_down(false);
    Json(serde_json::json!({ "fault": "otel-collector", "enabled": false }))
}

/// Enable database connection fault.
async fn enable_database_connection(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_database_connection(true);
    Json(serde_json::json!({ "fault": "database-connection", "enabled": true }))
}

/// Disable database connection fault.
async fn disable_database_connection(
    Extension(fault_state): Extension<Arc<FaultState>>,
) -> Json<serde_json::Value> {
    fault_state.set_database_connection(false);
    Json(serde_json::json!({ "fault": "database-connection", "enabled": false }))
}

pub async fn run(config: Config, telemetry: Telemetry) -> Result<(), AppError> {
    let addr: SocketAddr = config
        .bind_addr()
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid bind address: {e}")))?;
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        AppError::Internal(format!("failed to bind to {}: {e}", config.bind_addr()))
    })?;
    let metrics = crate::metrics::Metrics::init()
        .map_err(|e| AppError::Internal(format!("metrics init error: {e}")))?;
    let metrics_handle = metrics.clone();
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
    let app = app(
        pool.clone(),
        orders_client,
        fault_state,
        telemetry,
        config.fault_api_token,
    )
    .layer(MetricsLayer::new(metrics));
    info!(address = %addr, "gateway listening");
    let result = axum::serve(listener, app).await;
    let _ = metrics_handle.shutdown();
    pool.close().await;
    result.map_err(|e| AppError::Internal(format!("server error: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;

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
            Extension(Arc::new(FaultState::default())),
            Extension(telemetry),
        )
        .await
        .expect("ready should respond");
        assert!(!after.collector_down);
        assert_eq!(after.span_export_failures, 0);
        assert_eq!(after.log_export_failures, 0);
    }
}
