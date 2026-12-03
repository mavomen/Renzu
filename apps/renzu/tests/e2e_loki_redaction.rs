//! End-to-end test for P-07 Loki resilience and redaction.
//!
//! Verifies that sensitive values logged through the OTel Collector are redacted
//! before reaching Loki, both by the SDK `Redacted<T>` wrapper and by the
//! Collector `transform/redact` processor backstop.
//!
//! This test is gated behind the `RENZU_E2E=1` environment variable and requires
//! a live Compose stack (collector on 4318, Loki on 3100). It is skipped during
//! normal `cargo test` runs.

use reqwest::Client;
use serde_json::json;
use std::time::Duration;

const LOKI_QUERY_URL: &str = "http://127.0.0.1:3100/loki/api/v1/query";
const COLLECTOR_OTLP_LOGS_URL: &str = "http://127.0.0.1:4318/v1/logs";
const FAKE_SECRET: &str = "renzu-e2e-fake-secret-z9y8x7";
const SAFE_VALUE: &str = "renzu-e2e-safe-visible";

/// Send an OTLP log export request with a fake secret attribute to the collector.
async fn send_secret_log(client: &Client) {
    let payload = json!({
        "resourceLogs": [
            {
                "resource": {
                    "attributes": [
                        {"key": "service.name", "value": {"stringValue": "gateway"}},
                        {"key": "service.version", "value": {"stringValue": "0.0.0"}}
                    ]
                },
                "scopeLogs": [
                    {
                        "scope": {"name": "gateway.telemetry", "version": "0.0.0"},
                        "logRecords": [
                            {
                                "timeUnixNano": "0",
                                "body": {"stringValue": "e2e redaction probe"},
                                "attributes": [
                                    {"key": "password", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "token", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "secret", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "api_key", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "Authorization", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "Cookie", "value": {"stringValue": FAKE_SECRET}},
                                    {"key": "safe_attribute", "value": {"stringValue": SAFE_VALUE}}
                                ]
                            }
                        ]
                    }
                ]
            }
        ]
    });

    let resp = client
        .post(COLLECTOR_OTLP_LOGS_URL)
        .json(&payload)
        .send()
        .await
        .expect("should reach collector OTLP logs endpoint");
    assert!(
        resp.status().is_success(),
        "collector should accept logs, got {}",
        resp.status()
    );
}

/// Query Loki for a substring and return the number of matching result streams.
async fn loki_query_count(client: &Client, substring: &str) -> usize {
    let query = format!("|=\"{}\"", substring);
    let resp = client
        .get(LOKI_QUERY_URL)
        .query(&[("query", &query)])
        .send()
        .await
        .expect("should reach Loki query API");
    assert!(
        resp.status().is_success(),
        "Loki query should succeed for '{substring}', got {}",
        resp.status()
    );
    let body: serde_json::Value = resp
        .json()
        .await
        .expect("Loki response should be valid JSON");
    body["data"]["result"]
        .as_array()
        .map(|arr| arr.len())
        .unwrap_or(0)
}

/// Poll Loki until the substring appears or the deadline passes.
async fn poll_loki_until(client: &Client, substring: &str, deadline: Duration) -> usize {
    let start = std::time::Instant::now();
    let interval = Duration::from_secs(1);
    while start.elapsed() < deadline {
        let count = loki_query_count(client, substring).await;
        if count > 0 {
            return count;
        }
        tokio::time::sleep(interval).await;
    }
    loki_query_count(client, substring).await
}

#[tokio::test]
async fn loki_redacted_secrets_never_appear() {
    if std::env::var("RENZU_E2E").is_err() {
        return;
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("HTTP client should build");

    // Send a log record containing a fake secret across multiple sensitive keys.
    send_secret_log(&client).await;

    // Allow time for the Collector to batch, redact, and forward to Loki.
    tokio::time::sleep(Duration::from_secs(3)).await;

    // The fake secret must never appear in Loki (redacted by SDK or Collector).
    let secret_count = poll_loki_until(&client, FAKE_SECRET, Duration::from_secs(12)).await;
    assert_eq!(
        secret_count, 0,
        "fake secret '{FAKE_SECRET}' must be redacted before reaching Loki, \
         but it appeared in {secret_count} stream(s)"
    );

    // A non-sensitive attribute must still be visible (redaction is selective).
    let safe_count = loki_query_count(&client, SAFE_VALUE).await;
    assert!(
        safe_count > 0,
        "safe attribute '{SAFE_VALUE}' should remain visible in Loki"
    );
}
