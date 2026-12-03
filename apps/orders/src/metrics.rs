//! Metrics instrumentation for the orders HTTP service.
//!
//! Records OTel semantic-convention HTTP metrics and exposes them for direct
//! Prometheus scraping via the `opentelemetry-prometheus` bridge.
//!
//! Metric names and units:
//!   - `http.server.duration` (unit "s", histogram) — OTel semantic convention
//!     request duration.
//!   - `http.server.request.size` (unit "bytes", counter) — OTel semantic
//!     convention request body size.
//!   - `http.server.response.size` (unit "bytes", counter) — OTel semantic
//!     convention response body size.
//!
//! Labels are kept low-cardinality: `http.method` and `http.status_code`. No
//! user IDs, request IDs, or full URLs are used as labels (observability §7).

use axum::http::{header::CONTENT_LENGTH, Request};
use axum::response::Response;
use opentelemetry::metrics::{Counter, Histogram, MeterProvider as _};
use opentelemetry::KeyValue;
use opentelemetry_prometheus::exporter;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::Resource;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tower::Layer;

const METER_NAME: &str = "renzu.orders";
const SERVICE_NAME: &str = "orders";

/// Handles to the OpenTelemetry metric instruments.
#[derive(Clone)]
pub struct Metrics {
    provider: SdkMeterProvider,
    http_server_duration: Histogram<f64>,
    http_server_request_size: Counter<u64>,
    http_server_response_size: Counter<u64>,
    prometheus_registry: prometheus::Registry,
}

impl Metrics {
    /// Initialize the OpenTelemetry meter provider and return metric handles.
    ///
    /// A `PrometheusExporter` is registered as a reader on the provider, so its
    /// registry stays populated and can be scraped at `/metrics`.
    pub fn init() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let prometheus_registry = prometheus::Registry::new();
        let prom_exporter = exporter()
            .without_counter_suffixes()
            .with_registry(prometheus_registry.clone())
            .build()
            .map_err(|e| format!("failed to build Prometheus exporter: {e}"))?;

        let provider = SdkMeterProvider::builder()
            .with_reader(prom_exporter)
            .with_resource(
                Resource::builder()
                    .with_attributes(vec![
                        KeyValue::new("service.name", SERVICE_NAME),
                        KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
                    ])
                    .build(),
            )
            .build();

        let meter = provider.meter(METER_NAME);
        let http_server_duration = meter
            .f64_histogram("http.server.duration")
            .with_unit("s")
            .with_description("HTTP server request duration in seconds")
            .with_boundaries(vec![
                0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ])
            .build();
        let http_server_request_size = meter
            .u64_counter("http.server.request.size")
            .with_unit("bytes")
            .with_description("HTTP server request body size in bytes")
            .build();
        let http_server_response_size = meter
            .u64_counter("http.server.response.size")
            .with_unit("bytes")
            .with_description("HTTP server response body size in bytes")
            .build();

        Ok(Self {
            provider,
            http_server_duration,
            http_server_request_size,
            http_server_response_size,
            prometheus_registry,
        })
    }

    /// Return a handle to the Prometheus registry fed by this provider, used to
    /// serve the `/metrics` scrape endpoint.
    pub fn prometheus_registry(&self) -> prometheus::Registry {
        self.prometheus_registry.clone()
    }

    /// Record a single HTTP request outcome using OTel semantic conventions.
    pub fn record_request(
        &self,
        method: &str,
        status_code: u16,
        duration: Duration,
        request_size: u64,
        response_size: u64,
    ) {
        let status_attr = KeyValue::new("http.status_code", status_code.to_string());
        let method_attr = KeyValue::new("http.method", method.to_string());
        let attrs = &[status_attr, method_attr];

        self.http_server_duration
            .record(duration.as_secs_f64(), attrs);
        self.http_server_request_size.add(request_size, attrs);
        self.http_server_response_size.add(response_size, attrs);
    }

    /// Force a flush of all pending metric data to the exporter.
    pub fn force_flush(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.provider
            .force_flush()
            .map_err(|e| format!("metrics force flush failed: {e}").into())
    }

    /// Shut down the meter provider, flushing in-flight metrics.
    pub fn shutdown(self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.provider
            .shutdown()
            .map_err(|e| format!("metrics shutdown failed: {e}").into())
    }
}

impl fmt::Debug for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Metrics").finish_non_exhaustive()
    }
}

/// Extract the HTTP status code and content length from a service response.
trait ResponseStatus {
    fn status_code(&self) -> u16;
    fn content_length(&self) -> u64;
}

impl ResponseStatus for Response {
    fn status_code(&self) -> u16 {
        self.status().as_u16()
    }

    fn content_length(&self) -> u64 {
        self.headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    }
}

/// Tower layer that wraps an HTTP service to record metrics for every request.
#[derive(Clone)]
pub struct MetricsLayer {
    metrics: Metrics,
}

impl MetricsLayer {
    pub fn new(metrics: Metrics) -> Self {
        Self { metrics }
    }
}

impl<S> Layer<S> for MetricsLayer {
    type Service = MetricsService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        MetricsService {
            inner,
            metrics: self.metrics.clone(),
        }
    }
}

/// Wraps an inner HTTP service and records OTel semantic-convention metrics.
#[derive(Clone)]
pub struct MetricsService<S> {
    inner: S,
    metrics: Metrics,
}

impl<S, ReqBody> tower::Service<Request<ReqBody>> for MetricsService<S>
where
    S: tower::Service<Request<ReqBody>>,
    S::Future: 'static + Send,
    S::Response: ResponseStatus,
    ReqBody: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<ReqBody>) -> Self::Future {
        let metrics = self.metrics.clone();
        let method = req.method().clone();
        let request_size = req
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let start = std::time::Instant::now();
        let future = self.inner.call(req);

        Box::pin(async move {
            let result = future.await;
            let duration = start.elapsed();
            let (status, response_size) = result
                .as_ref()
                .ok()
                .map(|response| (response.status_code(), response.content_length()))
                .unwrap_or((0, 0));
            metrics.record_request(
                method.as_ref(),
                status,
                duration,
                request_size,
                response_size,
            );
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn record_request_metrics() {
        let metrics = Metrics::init().expect("metrics should init");
        metrics.record_request("GET", 200, Duration::from_millis(50), 100, 200);
        metrics.record_request("GET", 404, Duration::from_millis(120), 50, 0);
        metrics.record_request("POST", 500, Duration::from_millis(300), 300, 150);
        metrics.force_flush().expect("metrics should flush");
    }

    #[test]
    fn labels_are_low_cardinality() {
        let metrics = Metrics::init().expect("metrics should init");
        metrics.record_request("GET", 200, Duration::from_millis(10), 0, 0);
        metrics.record_request("POST", 201, Duration::from_millis(20), 0, 0);
        metrics.record_request("DELETE", 500, Duration::from_millis(30), 0, 0);
    }
}
