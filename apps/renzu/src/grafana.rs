//! Grafana annotation client for experiment windows.
//!
//! Calls Grafana's HTTP annotation API to mark the start and end of fault
//! injection windows so every Grafana graph shows exactly when a fault was
//! active. All calls are best-effort: failures are logged as warnings and
//! never propagated as errors.

use reqwest::Client;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// Grafana base URL from `RENZU_GRAFANA_URL`, defaulting to local Grafana.
pub fn grafana_base_url() -> String {
    std::env::var("RENZU_GRAFANA_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:3000".to_string())
}

/// Read Grafana basic-auth credentials from the environment.
///
/// Returns `None` when either `RENZU_GRAFANA_USER` or
/// `RENZU_GRAFANA_PASSWORD` is missing or blank, so callers can fall back to
/// an unauthenticated (best-effort) request.
fn grafana_credentials() -> Option<(String, String)> {
    let user = std::env::var("RENZU_GRAFANA_USER")
        .ok()
        .filter(|v| !v.trim().is_empty())?;
    let password = std::env::var("RENZU_GRAFANA_PASSWORD")
        .ok()
        .filter(|v| !v.trim().is_empty())?;
    Some((user, password))
}

/// Current time in epoch milliseconds.
fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Payload for creating a Grafana annotation.
#[derive(Serialize)]
struct CreateAnnotation {
    time: u64,
    tags: Vec<String>,
    text: String,
}

/// Payload for closing a Grafana annotation.
#[derive(Serialize)]
struct CloseAnnotation {
    #[serde(rename = "timeEnd")]
    time_end: u64,
}

/// Create a Grafana annotation marking the start of an experiment window.
///
/// Returns the annotation ID on success, or a descriptive error string.
/// Callers treat failures as non-fatal warnings.
pub async fn create_annotation(
    client: &Client,
    grafana_base: &str,
    scenario: &str,
    fault_type: &str,
) -> Result<String, String> {
    let url = format!("{}/api/annotations", grafana_base.trim_end_matches('/'));
    let tags = vec![scenario.to_string(), fault_type.to_string()];
    let body = CreateAnnotation {
        time: now_epoch_ms(),
        tags,
        text: format!("{scenario} — {fault_type}"),
    };

    let mut request = client.post(&url).json(&body);
    if let Some((user, password)) = grafana_credentials() {
        request = request.basic_auth(&user, Some(&password));
    }

    let response = request
        .send()
        .await
        .map_err(|e| format!("failed to create Grafana annotation: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("create annotation returned {}", response.status()));
    }

    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("invalid create annotation response: {e}"))?;
    value
        .get("id")
        .and_then(|id| id.as_str())
        .map(|id| id.to_string())
        .ok_or_else(|| "create annotation response missing id".to_string())
}

/// Close a Grafana annotation by ID, marking the end of an experiment window.
///
/// Returns `Ok(())` on success, or a descriptive error string. Callers treat
/// failures as non-fatal warnings.
pub async fn close_annotation(
    client: &Client,
    grafana_base: &str,
    annotation_id: &str,
) -> Result<(), String> {
    let url = format!(
        "{}/api/annotations/{}",
        grafana_base.trim_end_matches('/'),
        annotation_id
    );
    let body = CloseAnnotation {
        time_end: now_epoch_ms(),
    };

    let mut request = client.put(&url).json(&body);
    if let Some((user, password)) = grafana_credentials() {
        request = request.basic_auth(&user, Some(&password));
    }

    let response = request
        .send()
        .await
        .map_err(|e| format!("failed to close Grafana annotation: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("close annotation returned {}", response.status()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static GRAFANA_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn grafana_base_url_defaults_to_local() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::remove_var("RENZU_GRAFANA_URL");
        assert_eq!(grafana_base_url(), "http://127.0.0.1:3000");
    }

    #[test]
    fn grafana_base_url_uses_env_override() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_GRAFANA_URL", "http://grafana:3000");
        assert_eq!(grafana_base_url(), "http://grafana:3000");
        std::env::remove_var("RENZU_GRAFANA_URL");
    }

    #[test]
    fn grafana_base_url_ignores_blank_env() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_GRAFANA_URL", "   ");
        assert_eq!(grafana_base_url(), "http://127.0.0.1:3000");
        std::env::remove_var("RENZU_GRAFANA_URL");
    }

    #[test]
    fn grafana_credentials_returns_none_when_missing() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::remove_var("RENZU_GRAFANA_USER");
        std::env::remove_var("RENZU_GRAFANA_PASSWORD");
        assert!(grafana_credentials().is_none());
    }

    #[test]
    fn grafana_credentials_returns_none_when_blank() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_GRAFANA_USER", "admin");
        std::env::set_var("RENZU_GRAFANA_PASSWORD", "   ");
        assert!(grafana_credentials().is_none());
        std::env::remove_var("RENZU_GRAFANA_USER");
        std::env::remove_var("RENZU_GRAFANA_PASSWORD");
    }

    #[test]
    fn grafana_credentials_returns_both_when_set() {
        let _guard = GRAFANA_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_GRAFANA_USER", "admin");
        std::env::set_var("RENZU_GRAFANA_PASSWORD", "secret");
        let creds = grafana_credentials().expect("creds should be present");
        assert_eq!(creds, ("admin".to_string(), "secret".to_string()));
        std::env::remove_var("RENZU_GRAFANA_USER");
        std::env::remove_var("RENZU_GRAFANA_PASSWORD");
    }

    #[test]
    fn create_annotation_payload_has_tags_and_text() {
        let body = CreateAnnotation {
            time: 1_700_000_000_000,
            tags: vec![
                "otel-collector-down".to_string(),
                "collector-unavailable".to_string(),
            ],
            text: "otel-collector-down — collector-unavailable".to_string(),
        };
        let json = serde_json::to_string(&body).expect("serializable");
        assert!(json.contains("\"time\":1700000000000"));
        assert!(json.contains("\"tags\":[\"otel-collector-down\",\"collector-unavailable\"]"));
        assert!(json.contains("\"text\":\"otel-collector-down — collector-unavailable\""));
    }

    #[test]
    fn close_annotation_payload_has_time_end() {
        let body = CloseAnnotation {
            time_end: 1_700_000_001_000,
        };
        let json = serde_json::to_string(&body).expect("serializable");
        assert!(json.contains("\"timeEnd\":1700000001000"));
    }

    #[test]
    fn now_epoch_ms_is_nonzero_after_epoch() {
        assert!(now_epoch_ms() > 1_700_000_000_000);
    }
}
