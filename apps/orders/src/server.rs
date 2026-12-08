use axum::extract::{Extension, Path, Request, State};
use axum::http::header::{CONTENT_TYPE, RETRY_AFTER};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response, Result};
use axum::routing::get;
use axum::Router;
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry_http::HeaderExtractor;
use prometheus::{Encoder as _, TextEncoder};
use serde::Serialize;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::Semaphore;
use tracing::{info, instrument, Span};
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

use crate::config::Config;
use crate::error::AppError;
use crate::metrics::MetricsLayer;
use crate::telemetry::Telemetry;
use tower_http::trace::TraceLayer;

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
            let mut response = (StatusCode::SERVICE_UNAVAILABLE, axum::Json(body)).into_response();
            response
                .headers_mut()
                .insert(RETRY_AFTER, axum::http::HeaderValue::from_static("2"));
            Ok(response)
        }
    }
}

pub fn app(
    telemetry: Telemetry,
    semaphore: Arc<Semaphore>,
    metrics_registry: Option<prometheus::Registry>,
) -> Router {
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/", get(root))
        .route("/order/:id", get(order));

    // Direct Prometheus scrape endpoint for the orders service's own metrics.
    if let Some(registry) = metrics_registry {
        router = router
            .route("/metrics", get(metrics_handler))
            .layer(Extension(registry));
    }

    router
        .layer(Extension(telemetry))
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<_>| {
                let parent_context = opentelemetry::global::get_text_map_propagator(|propagator| {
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
            }),
        )
        .layer(middleware::from_fn_with_state(semaphore, load_shedding))
}

async fn health() -> Json<HealthResponse> {
    tracing::info!(route = "/health", "health check requested");
    Json(HealthResponse {
        status: "healthy".to_string(),
        service: "orders".to_string(),
    })
}

async fn ready(Extension(telemetry): Extension<Telemetry>) -> Json<ReadyResponse> {
    // Telemetry export failure: report not ready so load balancers stop sending
    // traffic to a service that cannot export its own telemetry.
    let status = if telemetry.export_healthy() {
        "ready"
    } else {
        "not ready"
    };
    Json(ReadyResponse {
        status: status.to_string(),
        service: "orders".to_string(),
        span_export_failures: telemetry.export_failures(),
        log_export_failures: telemetry.log_export_failures(),
    })
}

async fn root() -> Json<serde_json::Value> {
    Json(json!({
        "service": "orders",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoints": ["/", "/health", "/ready", "/order/:id", "/metrics"],
    }))
}

/// Serve the Prometheus text exposition format for direct scraping.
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

#[instrument(name = "GET /order/:id", skip_all, fields(http.method = "GET", http.route = "/order/:id"))]
async fn order(Path(id): Path<String>) -> Json<serde_json::Value> {
    let span = Span::current();
    span.record("order.id", &id);
    Json(json!({
        "order_id": id,
        "status": "fulfilled",
        "service": "orders",
    }))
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
    let metrics_registry = metrics.prometheus_registry();
    let max_concurrent: usize = std::env::var("RENZU_MAX_CONCURRENT_REQUESTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let semaphore = Arc::new(Semaphore::new(max_concurrent));
    let mut app_builder = app(telemetry, semaphore, Some(metrics_registry));
    app_builder = app_builder.layer(MetricsLayer::new(metrics.clone()));
    let app = app_builder;
    info!(address = %addr, "orders service listening");
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    let _ = metrics.shutdown();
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
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    use tower::util::ServiceExt;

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
    async fn ready_reports_log_export_failure() {
        let Json(response) = ready(Extension(Telemetry::with_counters(0, 2))).await;

        assert_eq!(response.status, "not ready");
        assert_eq!(response.service, "orders");
        assert_eq!(response.span_export_failures, 0);
        assert_eq!(response.log_export_failures, 2);

        let value = serde_json::to_value(&response).expect("response should serialize");
        assert_eq!(value["status"], "not ready");
        assert_eq!(value["span_export_failures"], 0);
        assert_eq!(value["log_export_failures"], 2);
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
        assert_eq!(response.status(), StatusCode::OK);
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
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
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

        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("app should respond");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

        drop(_permit);
        let request = Request::builder()
            .uri("/health")
            .body(axum::body::Body::empty())
            .expect("request should build");
        let response = app.oneshot(request).await.expect("app should respond");
        assert_eq!(response.status(), StatusCode::OK);
    }
}
