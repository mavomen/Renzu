use axum::{
    http::{header::WWW_AUTHENTICATE, Request, StatusCode},
    Router,
};

use gateway::telemetry::{Redacted, Telemetry};
use http_body_util::{BodyExt, Empty, Full};
use hyper_util::rt::TokioIo;
use opentelemetry_proto::tonic::{
    collector::logs::v1::ExportLogsServiceRequest, collector::trace::v1::ExportTraceServiceRequest,
    common::v1::any_value::Value, common::v1::AnyValue,
};
use prost::Message;
use sqlx::postgres::PgPoolOptions;
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;

static TELEMETRY_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static SHARED_TELEMETRY: OnceLock<Telemetry> = OnceLock::new();

const FAULT_API_TOKEN: &str = "test-fault-token";

fn bearer_header() -> String {
    format!("Bearer {FAULT_API_TOKEN}")
}

/// Serialize tests that mutate telemetry environment variables or install
/// tracing subscribers; both are process-global.
async fn telemetry_test_guard() -> tokio::sync::MutexGuard<'static, ()> {
    TELEMETRY_TEST_LOCK.lock().await
}

/// Synchronous counterpart for tests that do not run on a Tokio runtime.
fn blocking_telemetry_test_guard() -> tokio::sync::MutexGuard<'static, ()> {
    TELEMETRY_TEST_LOCK.blocking_lock()
}

#[derive(Clone, Debug)]
struct OtlpSpan {
    name: String,
    trace_id: String,
    span_id: String,
    parent_span_id: String,
    attributes: HashMap<String, String>,
}

#[derive(Clone, Debug)]
struct OtlpLogRecord {
    trace_id: String,
    span_id: String,
    #[allow(dead_code)]
    severity_text: String,
    body: Option<String>,
}

async fn collect_incoming(body: hyper::body::Incoming) -> Vec<u8> {
    let collected = body.collect().await.expect("body should read");
    collected.to_bytes().to_vec()
}

fn any_value_to_string(value: &AnyValue) -> String {
    match &value.value {
        Some(Value::StringValue(s)) => s.clone(),
        Some(Value::IntValue(i)) => i.to_string(),
        Some(Value::DoubleValue(d)) => d.to_string(),
        Some(Value::BoolValue(b)) => b.to_string(),
        _ => String::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn health_span_exported_to_otlp_receiver() {
    let _guard = telemetry_test_guard().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test receiver should bind");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let endpoint = format!("http://{addr}/v1/traces");

    let spans: Arc<Mutex<Vec<OtlpSpan>>> = Arc::new(Mutex::new(Vec::new()));
    let spans_svc = spans.clone();

    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let spans = spans_svc.clone();
        async move {
            if req.method() == hyper::http::Method::POST && req.uri().path() == "/v1/traces" {
                let bytes = collect_incoming(req.into_body()).await;
                if let Ok(request) = ExportTraceServiceRequest::decode(&bytes[..]) {
                    for resource_spans in request.resource_spans {
                        for scope_spans in resource_spans.scope_spans {
                            for span in scope_spans.spans {
                                let mut attributes = HashMap::new();
                                for attr in span.attributes {
                                    let key = attr.key;
                                    attributes.insert(
                                        key,
                                        attr.value
                                            .map(|v| any_value_to_string(&v))
                                            .unwrap_or_default(),
                                    );
                                }
                                let trace_id = hex::encode(&span.trace_id);
                                let span_id = hex::encode(&span.span_id);
                                let parent_span_id = hex::encode(&span.parent_span_id);
                                spans
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(OtlpSpan {
                                        name: span.name,
                                        trace_id,
                                        span_id,
                                        parent_span_id,
                                        attributes,
                                    });
                            }
                        }
                    }
                }
                Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
            } else {
                Ok::<_, hyper::Error>(
                    hyper::Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Empty::<hyper::body::Bytes>::new())
                        .unwrap(),
                )
            }
        }
    });

    let receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = service.clone();
            // Each exporter keeps its connection alive, so serve connections
            // concurrently or the log export cannot reach this receiver.
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    // Allow the receiver to start accepting connections.
    tokio::time::sleep(Duration::from_millis(25)).await;

    std::env::set_var("RENZU_OTLP_ENDPOINT", &endpoint);
    let telemetry = Telemetry::init("info").expect("telemetry should initialize");

    let router = app_with_telemetry(telemetry.clone());
    let request = Request::builder()
        .uri("/health")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    // The span is held by the response body (ResponseBody in tower_http). Drop
    // the response so the span closes and is handed to the batch processor,
    // then flush so the span is guaranteed to have reached the receiver.
    drop(response);
    telemetry.force_flush();

    let received: Vec<_> = spans
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect();
    let span = received
        .iter()
        .find(|s| {
            s.name == "http.request" && s.attributes.get("route") == Some(&"/health".to_string())
        })
        .cloned()
        .expect("expected GET /health span to be exported to OTLP receiver");
    assert_eq!(span.attributes.get("route"), Some(&"/health".to_string()));
    assert_eq!(span.attributes.get("method"), Some(&"GET".to_string()));

    drop(receiver);
    std::env::remove_var("RENZU_OTLP_ENDPOINT");
    telemetry.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn error_span_exported_to_otlp_receiver() {
    let _guard = telemetry_test_guard().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test receiver should bind");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let endpoint = format!("http://{addr}/v1/traces");

    let spans: Arc<Mutex<Vec<OtlpSpan>>> = Arc::new(Mutex::new(Vec::new()));
    let spans_svc = spans.clone();

    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let spans = spans_svc.clone();
        async move {
            if req.method() == hyper::http::Method::POST && req.uri().path() == "/v1/traces" {
                let bytes = collect_incoming(req.into_body()).await;
                if let Ok(request) = ExportTraceServiceRequest::decode(&bytes[..]) {
                    for resource_spans in request.resource_spans {
                        for scope_spans in resource_spans.scope_spans {
                            for span in scope_spans.spans {
                                let mut attributes = HashMap::new();
                                for attr in span.attributes {
                                    let key = attr.key;
                                    attributes.insert(
                                        key,
                                        attr.value
                                            .map(|v| any_value_to_string(&v))
                                            .unwrap_or_default(),
                                    );
                                }
                                let trace_id = hex::encode(&span.trace_id);
                                let span_id = hex::encode(&span.span_id);
                                let parent_span_id = hex::encode(&span.parent_span_id);
                                spans
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(OtlpSpan {
                                        name: span.name,
                                        trace_id,
                                        span_id,
                                        parent_span_id,
                                        attributes,
                                    });
                            }
                        }
                    }
                }
                Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
            } else {
                Ok::<_, hyper::Error>(
                    hyper::Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Empty::<hyper::body::Bytes>::new())
                        .unwrap(),
                )
            }
        }
    });

    let receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = service.clone();
            // Each exporter keeps its connection alive, so serve connections
            // concurrently or the log export cannot reach this receiver.
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    // Allow the receiver to start accepting connections.
    tokio::time::sleep(Duration::from_millis(25)).await;

    std::env::set_var("RENZU_OTLP_ENDPOINT", &endpoint);
    let telemetry = Telemetry::init("info").expect("telemetry should initialize");

    let router = app_with_telemetry(telemetry.clone());

    // Enable controlled error fault so /order/123 returns 500.
    let fault_request = Request::builder()
        .uri("/faults/controlled-error")
        .method("POST")
        .header("authorization", bearer_header())
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"message":"simulated gateway error"}"#,
        ))
        .unwrap();
    let fault_response = router
        .clone()
        .oneshot(fault_request)
        .await
        .expect("service should respond");
    assert_eq!(fault_response.status(), StatusCode::OK);

    // Hit /order/123: controlled error fault makes it return 500.
    let request = Request::builder()
        .uri("/order/123")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // The span is held by the response body. Drop the response so the span
    // closes and is handed to the batch processor, then flush.
    drop(response);
    telemetry.force_flush();

    let received: Vec<_> = spans
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect();
    let span = received
        .iter()
        .find(|s| {
            s.name == "http.request" && s.attributes.get("route") == Some(&"/order/123".to_string())
        })
        .cloned()
        .expect("expected /order/123 error span to be exported to OTLP receiver");
    assert_eq!(
        span.attributes.get("route"),
        Some(&"/order/123".to_string())
    );
    assert_eq!(span.attributes.get("method"), Some(&"GET".to_string()));

    drop(receiver);
    std::env::remove_var("RENZU_OTLP_ENDPOINT");
    telemetry.shutdown();
}

#[tokio::test]
async fn health_endpoint_returns_healthy() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/health")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["status"], "healthy");
    assert_eq!(value["service"], "gateway");
}

#[tokio::test]
async fn ready_endpoint_returns_ready() {
    let _guard = telemetry_test_guard().await;
    // Only assert "ready" when a real test database is available.
    // With a lazy pool (no DB), the endpoint returns "not ready" gracefully.
    if std::env::var("RENZU_TEST_DATABASE_URL").is_err() {
        // No test database: verify the endpoint responds and reports not ready.
        let router = test_app();
        let request = Request::builder()
            .uri("/ready")
            .method("GET")
            .body(axum::body::Body::empty())
            .unwrap();

        let response = router
            .oneshot(request)
            .await
            .expect("service should respond");
        assert_eq!(response.status(), StatusCode::OK);

        let bytes = collect_body(response).await;
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["status"], "not ready");
        assert_eq!(value["service"], "gateway");
        return;
    }

    // Real test database available: verify the endpoint reports ready.
    let pool = Arc::new({
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect(&std::env::var("RENZU_TEST_DATABASE_URL").unwrap())
            .await
            .expect("test database should be reachable");
        pool
    });
    let orders_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(1))
        .build()
        .expect("client");
    let orders_url = "http://127.0.0.1:1/ready".to_string();
    let fault_state = Arc::new(gateway::server::FaultState::default());
    let telemetry = gateway::telemetry::Telemetry::init("info").expect("telemetry init");
    let router = gateway::server::app(
        pool,
        orders_client,
        orders_url.clone(),
        fault_state,
        telemetry,
        Some(FAULT_API_TOKEN.to_string()),
        Arc::new(Semaphore::new(100)),
        None,
    );
    let request = Request::builder()
        .uri("/ready")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["status"], "ready");
    assert_eq!(value["service"], "gateway");
}

#[tokio::test]
async fn root_endpoint_returns_metadata() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["service"], "gateway");
    assert!(value["endpoints"].is_array());
}

#[tokio::test]
async fn unknown_route_returns_not_found() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/no-such-route")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// Build a test router with a database pool and fault state, returning the telemetry handle.
///
/// Uses `connect_lazy` so no real database connection is established;
/// database-dependent endpoints will return "not ready" gracefully.
fn test_app_with_telemetry() -> (Router, Telemetry) {
    let telemetry = gateway::telemetry::Telemetry::init("info").expect("telemetry init");
    let router = app_with_telemetry(telemetry.clone());
    (router, telemetry)
}

/// Build a test router with a database pool and fault state.
///
/// Uses `connect_lazy` so no real database connection is established;
/// database-dependent endpoints will return "not ready" gracefully.
fn test_app() -> Router {
    let telemetry = SHARED_TELEMETRY
        .get_or_init(|| Telemetry::init("info").expect("telemetry init"))
        .clone();
    app_with_telemetry(telemetry)
}

/// Build a router using a caller-owned telemetry handle so the provider stays
/// alive for the duration of a telemetry assertion.
fn app_with_telemetry(telemetry: Telemetry) -> Router {
    let pool = test_pool();
    let orders_client = test_orders_client();
    router_with_fault_token(
        pool,
        orders_client,
        Arc::new(gateway::server::FaultState::default()),
        telemetry,
        Some(FAULT_API_TOKEN),
        "http://127.0.0.1:1/ready".to_string(),
    )
}

/// Build a router with the fault API disabled, matching the service default.
fn test_app_without_fault_api() -> Router {
    let telemetry = SHARED_TELEMETRY
        .get_or_init(|| Telemetry::init("info").expect("telemetry init"))
        .clone();
    let pool = test_pool();
    let orders_client = test_orders_client();
    router_with_fault_token(
        pool,
        orders_client,
        Arc::new(gateway::server::FaultState::default()),
        telemetry,
        None,
        "http://127.0.0.1:1/ready".to_string(),
    )
}

fn test_pool() -> Arc<sqlx::PgPool> {
    Arc::new(
        PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://renzu:renzu@127.0.0.1:5432/renzu")
            .expect("test database pool should be created"),
    )
}

fn test_orders_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(1))
        .build()
        .expect("orders client should be created")
}

fn router_with_fault_token(
    pool: Arc<sqlx::PgPool>,
    orders_client: reqwest::Client,
    fault_state: Arc<gateway::server::FaultState>,
    telemetry: Telemetry,
    token: Option<&str>,
    orders_url: String,
) -> Router {
    gateway::server::app(
        pool,
        orders_client,
        orders_url,
        fault_state,
        telemetry,
        token.map(str::to_string),
        Arc::new(Semaphore::new(100)),
        None,
    )
}

/// Collect an axum response body into bytes.
async fn collect_body(response: axum::response::Response) -> Vec<u8> {
    let collected = response
        .into_body()
        .collect()
        .await
        .expect("body should read");
    collected.to_bytes().to_vec()
}

/// A buffering test writer that captures log output into a shared byte buffer.
struct CapturedLogs(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for CapturedLogs {
    type Writer = CapturedLogWriter;
    fn make_writer(&'a self) -> Self::Writer {
        CapturedLogWriter(self.0.clone())
    }
}

struct CapturedLogWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CapturedLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Builds a JSON test subscriber that uses the same `ServiceFields` event
/// formatter as `Telemetry::init`, writing into the provided buffer.
fn json_subscriber(captured: Arc<Mutex<Vec<u8>>>) -> impl tracing::Subscriber {
    let fmt_layer = tracing_subscriber::fmt::layer()
        .json()
        .event_format(gateway::telemetry::ServiceFields)
        .with_writer(CapturedLogs(captured));
    tracing_subscriber::registry().with(fmt_layer)
}

#[test]
fn redacted_value_emits_redacted() {
    let _guard = blocking_telemetry_test_guard();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured.clone();
    let subscriber = json_subscriber(captured);

    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(auth = %Redacted(&"s3cr3t-token"), "user logged in");
        tracing::info!(password = ?Redacted(&"hunter2"), "password set");
    });

    let output = String::from_utf8_lossy(&captured_clone.lock().unwrap()).to_string();

    let lines: Vec<&str> = output.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 2, "expected two log lines, got:\n{output}");

    for line in &lines {
        let value: serde_json::Value =
            serde_json::from_str(line).expect("log line should be valid JSON");
        let fields = value["fields"]
            .as_object()
            .expect("fields should be an object");
        assert!(
            !fields
                .values()
                .any(|v| v.as_str() == Some("s3cr3t-token") || v.as_str() == Some("hunter2")),
            "secret value must not appear in log: {line}"
        );
        assert!(
            fields.values().any(|v| v.as_str() == Some("[REDACTED]")),
            "redacted value must render as [REDACTED]: {line}"
        );
    }
}

#[test]
fn log_events_carries_service_and_environment_fields() {
    let _guard = blocking_telemetry_test_guard();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured.clone();
    let subscriber = json_subscriber(captured);

    tracing::subscriber::with_default(subscriber, || {
        std::env::set_var("RENZU_ENVIRONMENT", "local");
        tracing::info!("starting gateway service");
    });

    let output = String::from_utf8_lossy(&captured_clone.lock().unwrap()).to_string();
    std::env::remove_var("RENZU_ENVIRONMENT");

    let lines: Vec<&str> = output.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 1, "expected one log line, got:\n{output}");

    let value: serde_json::Value =
        serde_json::from_str(lines[0]).expect("log line should be valid JSON");
    assert_eq!(value["service.name"], "gateway");
    assert_eq!(value["service.version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(value["environment"], "local");
}

#[tokio::test]
async fn order_forward_returns_not_ready_when_orders_unavailable() {
    let _guard = telemetry_test_guard().await;
    // With no orders service running, the /order/:id endpoint should return
    // an error (502) rather than crashing, demonstrating downstream failure
    // handling.
    let router = test_app();
    let request = Request::builder()
        .uri("/order/123")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    // Orders service is unavailable, so gateway returns an error
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn order_forward_propagates_traceparent() {
    let _guard = telemetry_test_guard().await;
    // When a traceparent header is present, it should be forwarded to the
    // orders service. We verify the handler constructs the request correctly
    // by checking the response is an error (orders unavailable) but the
    // handler didn't panic.
    let router = test_app();
    let request = Request::builder()
        .uri("/order/456")
        .method("GET")
        .header(
            "traceparent",
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
        )
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    // Orders service unavailable, but traceparent was forwarded without panic
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test(flavor = "multi_thread")]
async fn order_forward_injects_gateway_trace_context() {
    let _guard = telemetry_test_guard().await;

    // Local OTLP receiver for the gateway's exported span.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test receiver should bind");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let endpoint = format!("http://{addr}/v1/traces");
    let spans: Arc<Mutex<Vec<OtlpSpan>>> = Arc::new(Mutex::new(Vec::new()));
    let spans_svc = spans.clone();
    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let spans = spans_svc.clone();
        async move {
            if req.method() == hyper::http::Method::POST && req.uri().path() == "/v1/traces" {
                let bytes = collect_incoming(req.into_body()).await;
                if let Ok(request) = ExportTraceServiceRequest::decode(&bytes[..]) {
                    for resource_spans in request.resource_spans {
                        for scope_spans in resource_spans.scope_spans {
                            for span in scope_spans.spans {
                                let mut attributes = HashMap::new();
                                for attr in span.attributes {
                                    attributes.insert(
                                        attr.key,
                                        attr.value
                                            .map(|v| any_value_to_string(&v))
                                            .unwrap_or_default(),
                                    );
                                }
                                spans
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(OtlpSpan {
                                        name: span.name,
                                        trace_id: hex::encode(&span.trace_id),
                                        span_id: hex::encode(&span.span_id),
                                        parent_span_id: hex::encode(&span.parent_span_id),
                                        attributes,
                                    });
                            }
                        }
                    }
                }
            }
            Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
        }
    });
    let receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = service.clone();
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    tokio::time::sleep(Duration::from_millis(25)).await;

    // Minimal orders service that records the traceparent it receives.
    let orders_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test orders listener should bind");
    let orders_addr = orders_listener.local_addr().expect("local addr");
    let captured_traceparent = Arc::new(Mutex::new(None::<String>));
    let captured_svc = captured_traceparent.clone();
    let orders_service =
        hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
            let captured = captured_svc.clone();
            async move {
                *captured.lock().unwrap() = req
                    .headers()
                    .get("traceparent")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned);
                let body = Full::new(hyper::body::Bytes::from_static(
                    br#"{"status":"fulfilled"}"#,
                ));
                Ok::<_, hyper::Error>(
                    hyper::Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(body)
                        .expect("test response should build"),
                )
            }
        });
    let orders_receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match orders_listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = orders_service.clone();
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    tokio::time::sleep(Duration::from_millis(25)).await;

    std::env::set_var("RENZU_OTLP_ENDPOINT", &endpoint);
    std::env::set_var("RENZU_ORDERS_URL", format!("http://{orders_addr}"));
    let telemetry = Telemetry::init("info").expect("telemetry should initialize");
    let router = app_with_telemetry(telemetry.clone());

    // The gateway must not forward this header verbatim: orders has to be
    // parented to the gateway span, not to the client span.
    let client_trace_id = "0af7651916cd43dd8448eb211c80319c";
    let client_span_id = "b7ad6b7169203331";
    let request = Request::builder()
        .uri("/order/propagation-probe")
        .method("GET")
        .header(
            "traceparent",
            format!("00-{client_trace_id}-{client_span_id}-01"),
        )
        .body(axum::body::Body::empty())
        .expect("test request should build");

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    telemetry.force_flush();

    let received: Vec<OtlpSpan> = spans.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let gateway_span = received
        .iter()
        .find(|span| {
            span.name == "http.request"
                && span.attributes.get("route") == Some(&"/order/propagation-probe".to_string())
        })
        .expect("expected gateway http.request span to be exported");
    assert_eq!(gateway_span.trace_id, client_trace_id);
    assert_eq!(gateway_span.parent_span_id, client_span_id);

    let injected = captured_traceparent
        .lock()
        .unwrap()
        .clone()
        .expect("orders should receive a traceparent header");
    let parts: Vec<&str> = injected.split('-').collect();
    assert_eq!(parts.len(), 4, "unexpected traceparent: {injected}");
    assert_eq!(parts[0], "00");
    assert_eq!(
        parts[1], gateway_span.trace_id,
        "trace ID must be preserved"
    );
    assert_eq!(
        parts[2], gateway_span.span_id,
        "orders must be parented to the gateway span"
    );
    assert_ne!(
        parts[2], client_span_id,
        "client span ID must not be forwarded"
    );
    assert_eq!(parts[3], "01");

    drop(orders_receiver);
    drop(receiver);
    std::env::remove_var("RENZU_ORDERS_URL");
    std::env::remove_var("RENZU_OTLP_ENDPOINT");
    telemetry.shutdown();
}

#[tokio::test]
async fn enable_db_latency_fault() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "database-latency");
    assert_eq!(value["enabled"], true);
}

#[tokio::test]
async fn disable_db_latency_fault() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    // First enable
    let request = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let _ = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");

    // Then disable
    let request = Request::builder()
        .uri("/faults/database-latency")
        .method("DELETE")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "database-latency");
    assert_eq!(value["enabled"], false);
}

#[tokio::test]
async fn enable_controlled_error_fault() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/faults/controlled-error")
        .method("POST")
        .header("authorization", bearer_header())
        .header("content-type", "application/json")
        .body(axum::body::Body::from(r#"{"message":"test error"}"#))
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "controlled-error");
    assert_eq!(value["enabled"], true);
    assert_eq!(value["message"], "test error");
}

#[tokio::test]
async fn controlled_error_returns_error_from_order() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    // Enable controlled error fault
    let request = Request::builder()
        .uri("/faults/controlled-error")
        .method("POST")
        .header("authorization", bearer_header())
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"message":"simulated gateway error"}"#,
        ))
        .unwrap();
    let _ = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");

    // Now order should return 500
    let request = Request::builder()
        .uri("/order/123")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn downstream_timeout_fault_toggle() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    // Enable
    let request = Request::builder()
        .uri("/faults/downstream-timeout")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    // Disable
    let request = Request::builder()
        .uri("/faults/downstream-timeout")
        .method("DELETE")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn otel_collector_fault_toggle() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    // Enable
    let request = Request::builder()
        .uri("/faults/otel-collector")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "otel-collector");
    assert_eq!(value["enabled"], true);

    // Disable
    let request = Request::builder()
        .uri("/faults/otel-collector")
        .method("DELETE")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "otel-collector");
    assert_eq!(value["enabled"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn collector_down_fault_blocks_and_resumes_span_export() {
    let _guard = telemetry_test_guard().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test receiver should bind");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let endpoint = format!("http://{addr}/v1/traces");

    let spans: Arc<Mutex<Vec<OtlpSpan>>> = Arc::new(Mutex::new(Vec::new()));
    let spans_svc = spans.clone();
    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let spans = spans_svc.clone();
        async move {
            if req.method() == hyper::http::Method::POST && req.uri().path() == "/v1/traces" {
                let bytes = collect_incoming(req.into_body()).await;
                if let Ok(request) = ExportTraceServiceRequest::decode(&bytes[..]) {
                    for resource_spans in request.resource_spans {
                        for scope_spans in resource_spans.scope_spans {
                            for span in scope_spans.spans {
                                let mut attributes = HashMap::new();
                                for attr in span.attributes {
                                    attributes.insert(
                                        attr.key,
                                        attr.value
                                            .map(|v| any_value_to_string(&v))
                                            .unwrap_or_default(),
                                    );
                                }
                                spans
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(OtlpSpan {
                                        name: span.name,
                                        trace_id: hex::encode(&span.trace_id),
                                        span_id: hex::encode(&span.span_id),
                                        parent_span_id: hex::encode(&span.parent_span_id),
                                        attributes,
                                    });
                            }
                        }
                    }
                }
                Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
            } else {
                Ok::<_, hyper::Error>(
                    hyper::Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Empty::<hyper::body::Bytes>::new())
                        .unwrap(),
                )
            }
        }
    });

    let receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = service.clone();
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    tokio::time::sleep(Duration::from_millis(25)).await;

    std::env::set_var("RENZU_OTLP_ENDPOINT", &endpoint);
    let (router, telemetry) = test_app_with_telemetry();

    async fn get_health(router: &Router) {
        let request = Request::builder()
            .uri("/health")
            .method("GET")
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router
            .clone()
            .oneshot(request)
            .await
            .expect("service should respond");
        assert_eq!(response.status(), StatusCode::OK);
        drop(response);
    }

    async fn toggle_fault(router: &Router, method: hyper::http::Method) {
        let request = Request::builder()
            .uri("/faults/otel-collector")
            .method(method)
            .header("authorization", bearer_header())
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router
            .clone()
            .oneshot(request)
            .await
            .expect("service should respond");
        assert_eq!(response.status(), StatusCode::OK);
    }

    // Baseline: a normal request produces an exported span.
    get_health(&router).await;
    telemetry.force_flush();
    let baseline = spans.lock().unwrap_or_else(|e| e.into_inner()).len();
    assert!(baseline > 0, "baseline span should be exported");

    // Fault active: requests still succeed, but no span reaches the receiver
    // and the injected block is not counted as a genuine export outage.
    toggle_fault(&router, hyper::http::Method::POST).await;
    get_health(&router).await;
    telemetry.force_flush();
    let during = spans.lock().unwrap_or_else(|e| e.into_inner()).len();
    assert_eq!(
        during, baseline,
        "span export should be blocked while the fault is active"
    );
    assert_eq!(
        telemetry.export_failures(),
        0,
        "deliberate fault must not count as an export outage"
    );

    // Recovery: clearing the fault restores span export.
    toggle_fault(&router, hyper::http::Method::DELETE).await;
    get_health(&router).await;
    telemetry.force_flush();
    let after = spans.lock().unwrap_or_else(|e| e.into_inner()).len();
    assert!(
        after > during,
        "span export should resume after the fault is cleared"
    );

    drop(receiver);
    std::env::remove_var("RENZU_OTLP_ENDPOINT");
    telemetry.shutdown();
}

#[tokio::test]
async fn database_connection_fault_toggle() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    // Enable
    let request = Request::builder()
        .uri("/faults/database-connection")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "database-connection");
    assert_eq!(value["enabled"], true);

    // With the fault enabled, /db/health reports the database as unreachable.
    let request = Request::builder()
        .uri("/db/health")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // And /ready reports not ready.
    let request = Request::builder()
        .uri("/ready")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["status"], "not ready");

    // Disable
    let request = Request::builder()
        .uri("/faults/database-connection")
        .method("DELETE")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault"], "database-connection");
    assert_eq!(value["enabled"], false);
}

#[tokio::test]
async fn root_endpoint_lists_new_fault_endpoints() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();
    let request = Request::builder()
        .uri("/")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault_api_enabled"], true);
    let endpoints = value["endpoints"]
        .as_array()
        .expect("endpoints should be an array");
    let endpoint_names: Vec<String> = endpoints
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();
    assert!(
        endpoint_names.contains(&"/faults/otel-collector".to_string()),
        "endpoints missing /faults/otel-collector: {endpoint_names:?}"
    );
    assert!(
        endpoint_names.contains(&"/faults/database-connection".to_string()),
        "endpoints missing /faults/database-connection: {endpoint_names:?}"
    );
}

#[tokio::test]
async fn fault_routes_absent_when_fault_api_disabled() {
    let _guard = telemetry_test_guard().await;
    let router = test_app_without_fault_api();
    let request = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn root_reports_fault_api_disabled() {
    let _guard = telemetry_test_guard().await;
    let router = test_app_without_fault_api();
    let request = Request::builder()
        .uri("/")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    let bytes = collect_body(response).await;
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["fault_api_enabled"], false);
    let endpoints = value["endpoints"]
        .as_array()
        .expect("endpoints should be an array");
    let endpoint_names: Vec<&str> = endpoints
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !endpoint_names.contains(&"/faults/database-latency"),
        "disabled fault API was advertised: {endpoint_names:?}"
    );
}

#[tokio::test]
async fn fault_routes_require_bearer_token() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();

    let missing = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(missing)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers().get(WWW_AUTHENTICATE).unwrap(), "Bearer");

    let wrong = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .header("authorization", "Bearer wrong-token")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(wrong)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let authorized = Request::builder()
        .uri("/faults/database-latency")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .oneshot(authorized)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn fault_expires_after_ttl_without_delete() {
    let _guard = telemetry_test_guard().await;
    let telemetry = Telemetry::with_counters(0, 0);
    let router = router_with_fault_token(
        test_pool(),
        test_orders_client(),
        Arc::new(gateway::server::FaultState::default()),
        telemetry.clone(),
        Some(FAULT_API_TOKEN),
        "http://127.0.0.1:1/ready".to_string(),
    );

    let enable = Request::builder()
        .uri("/faults/otel-collector?ttl_seconds=1&source=cli")
        .method("POST")
        .header("authorization", bearer_header())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(enable)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&collect_body(response).await).unwrap();
    assert_eq!(body["ttl_seconds"].as_u64(), Some(1));
    assert!(body["expires_at_unix_secs"].as_u64().is_some());

    let ready = Request::builder()
        .uri("/ready")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router
        .clone()
        .oneshot(ready)
        .await
        .expect("service should respond");
    let body: serde_json::Value = serde_json::from_slice(&collect_body(response).await).unwrap();
    assert_eq!(body["collector_down"], true);

    tokio::time::sleep(Duration::from_millis(1_300)).await;

    let ready = Request::builder()
        .uri("/ready")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(ready).await.expect("service should respond");
    let body: serde_json::Value = serde_json::from_slice(&collect_body(response).await).unwrap();
    assert_eq!(body["collector_down"], false);
}

#[tokio::test]
async fn invalid_fault_ttl_is_rejected() {
    let _guard = telemetry_test_guard().await;
    let router = test_app();

    for query in [
        "ttl_seconds=0",
        "ttl_seconds=3601",
        "ttl_seconds=abc",
        "source=other",
    ] {
        let request = Request::builder()
            .uri(format!("/faults/database-latency?{query}"))
            .method("POST")
            .header("authorization", bearer_header())
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router
            .clone()
            .oneshot(request)
            .await
            .expect("service should respond");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "query: {query}");
        let body: serde_json::Value =
            serde_json::from_slice(&collect_body(response).await).unwrap();
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty()),
            "expected JSON error for {query}: {body}"
        );
    }
}

#[test]
fn audit_log_records_fault_toggles() {
    let _guard = blocking_telemetry_test_guard();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured.clone();
    let subscriber = json_subscriber(captured);

    tracing::subscriber::with_default(subscriber, || {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should build");
        runtime.block_on(async {
            let telemetry = Telemetry::with_counters(0, 0);
            let router = router_with_fault_token(
                test_pool(),
                test_orders_client(),
                Arc::new(gateway::server::FaultState::default()),
                telemetry,
                Some(FAULT_API_TOKEN),
                "http://127.0.0.1:1/ready".to_string(),
            );

            let enable = Request::builder()
                .uri("/faults/database-latency?ttl_seconds=1&source=cli")
                .method("POST")
                .header("authorization", bearer_header())
                .body(axum::body::Body::empty())
                .unwrap();
            let response = router
                .clone()
                .oneshot(enable)
                .await
                .expect("service should respond");
            assert_eq!(response.status(), StatusCode::OK);

            let disable = Request::builder()
                .uri("/faults/database-latency?source=cli")
                .method("DELETE")
                .header("authorization", bearer_header())
                .body(axum::body::Body::empty())
                .unwrap();
            let response = router
                .oneshot(disable)
                .await
                .expect("service should respond");
            assert_eq!(response.status(), StatusCode::OK);
        });
    });

    let output = String::from_utf8_lossy(&captured_clone.lock().unwrap()).to_string();
    let audit_events: Vec<serde_json::Value> = output
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .filter(|value: &serde_json::Value| {
            value["target"].as_str() == Some("gateway::fault_audit")
        })
        .collect();
    assert_eq!(audit_events.len(), 2, "unexpected audit output:\n{output}");
    assert!(!output.contains(FAULT_API_TOKEN), "token leaked into log");

    let enable = audit_events
        .iter()
        .find(|event| event["fields"]["action"].as_str() == Some("enable"))
        .expect("enable audit event missing");
    assert_eq!(enable["fields"]["fault"], "database-latency");
    assert_eq!(enable["fields"]["source"], "cli");
    assert_eq!(enable["fields"]["ttl_seconds"].as_u64(), Some(1));
    assert!(enable["fields"]["expires_at_unix_secs"].as_u64().is_some());

    let disable = audit_events
        .iter()
        .find(|event| event["fields"]["action"].as_str() == Some("disable"))
        .expect("disable audit event missing");
    assert_eq!(disable["fields"]["fault"], "database-latency");
    assert_eq!(disable["fields"]["source"], "cli");
}

#[tokio::test(flavor = "multi_thread")]
async fn log_and_trace_share_trace_id() {
    let _guard = telemetry_test_guard().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test receiver should bind");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let endpoint = format!("http://{addr}/v1/traces");

    let spans: Arc<Mutex<Vec<OtlpSpan>>> = Arc::new(Mutex::new(Vec::new()));
    let spans_svc = spans.clone();

    let logs: Arc<Mutex<Vec<OtlpLogRecord>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_svc = logs.clone();

    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let spans = spans_svc.clone();
        let logs = logs_svc.clone();
        async move {
            let path = req.uri().path().to_string();
            let method = req.method().clone();
            let bytes = collect_incoming(req.into_body()).await;

            if method == hyper::http::Method::POST && path == "/v1/traces" {
                if let Ok(request) = ExportTraceServiceRequest::decode(&bytes[..]) {
                    for resource_spans in request.resource_spans {
                        for scope_spans in resource_spans.scope_spans {
                            for span in scope_spans.spans {
                                let mut attributes = HashMap::new();
                                for attr in span.attributes {
                                    let key = attr.key;
                                    attributes.insert(
                                        key,
                                        attr.value
                                            .map(|v| any_value_to_string(&v))
                                            .unwrap_or_default(),
                                    );
                                }
                                let trace_id = hex::encode(&span.trace_id);
                                let span_id = hex::encode(&span.span_id);
                                let parent_span_id = hex::encode(&span.parent_span_id);
                                spans
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push(OtlpSpan {
                                        name: span.name,
                                        trace_id,
                                        span_id,
                                        parent_span_id,
                                        attributes,
                                    });
                            }
                        }
                    }
                }
                Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
            } else if method == hyper::http::Method::POST && path == "/v1/logs" {
                if let Ok(request) = ExportLogsServiceRequest::decode(&bytes[..]) {
                    for resource_logs in request.resource_logs {
                        for scope_logs in resource_logs.scope_logs {
                            for log_record in scope_logs.log_records {
                                let trace_id = hex::encode(log_record.trace_id);
                                let span_id = hex::encode(log_record.span_id);
                                let severity_text = log_record.severity_text;
                                let body = log_record.body.map(|v| any_value_to_string(&v));
                                logs.lock().unwrap_or_else(|e| e.into_inner()).push(
                                    OtlpLogRecord {
                                        trace_id,
                                        span_id,
                                        severity_text,
                                        body,
                                    },
                                );
                            }
                        }
                    }
                }
                Ok::<_, hyper::Error>(hyper::Response::new(Empty::<hyper::body::Bytes>::new()))
            } else {
                Ok::<_, hyper::Error>(
                    hyper::Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Empty::<hyper::body::Bytes>::new())
                        .unwrap(),
                )
            }
        }
    });

    let receiver = tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(c) => c,
                Err(_) => return,
            };
            let svc = service.clone();
            // Each exporter keeps its connection alive, so serve connections
            // concurrently or the log export cannot reach this receiver.
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    // Allow the receiver to start accepting connections.
    tokio::time::sleep(Duration::from_millis(25)).await;

    std::env::set_var("RENZU_OTLP_ENDPOINT", &endpoint);
    let (router, telemetry) = test_app_with_telemetry();
    let request = Request::builder()
        .uri("/health")
        .method("GET")
        .body(axum::body::Body::empty())
        .unwrap();

    let response = router
        .oneshot(request)
        .await
        .expect("service should respond");
    assert_eq!(response.status(), StatusCode::OK);

    // The span is held by the response body. Drop the response so the span
    // closes and is handed to the batch processor, then flush so the span
    // and log records are guaranteed to have reached the receiver.
    drop(response);
    telemetry.force_flush();

    let received_spans: Vec<_> = spans
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect();
    let span = received_spans
        .iter()
        .find(|s| {
            s.name == "http.request" && s.attributes.get("route") == Some(&"/health".to_string())
        })
        .cloned()
        .expect("expected GET /health span to be exported to OTLP receiver");
    let span_trace_id = span.trace_id.clone();

    let received_logs: Vec<_> = logs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect();
    assert!(
        !received_logs.is_empty(),
        "expected at least one log record to be exported to OTLP receiver"
    );
    let log = received_logs
        .iter()
        .find(|l| {
            l.body
                .as_ref()
                .is_some_and(|b| b.contains("health check requested"))
        })
        .expect("expected log record for health check request");
    assert_eq!(
        log.trace_id, span_trace_id,
        "log trace_id should match span trace_id"
    );
    assert!(!log.span_id.is_empty(), "log record should have span_id");

    drop(receiver);
    std::env::remove_var("RENZU_OTLP_ENDPOINT");
    telemetry.shutdown();
}
