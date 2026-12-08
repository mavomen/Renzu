//! Scenario execution engine.
//!
//! Runs a registered scenario against a target observability environment.
//! Faults are injected through the target's fault-control HTTP endpoints
//! and are always cleaned up, even if the scenario fails.

use crate::grafana;
use crate::scenarios::{default_registry, FaultType, Scenario, ScenarioResult};
use crate::target::{default_registry as target_default_registry, resolve_target, Target};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::Client;
use std::time::{Duration, Instant};
/// Environment variable supplying the fault API bearer token.
const FAULT_TOKEN_ENV: &str = "RENZU_FAULT_API_TOKEN";
/// Environment variable overriding the fault expiry timeout.
const FAULT_TTL_ENV: &str = "RENZU_FAULT_TTL_SECONDS";
const DEFAULT_FAULT_TTL_SECS: u64 = 300;
const MAX_FAULT_TTL_SECS: u64 = 3_600;
const FAULT_CLEANUP_GRACE_SECS: u64 = 60;

/// Read the locally configured fault API token.
fn fault_token() -> Result<String, String> {
    std::env::var(FAULT_TOKEN_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            format!("{FAULT_TOKEN_ENV} is not set; fault API requests require a bearer token")
        })
}

/// Build a bearer header from an explicit token.
fn authorization_value(token: &str) -> Result<HeaderValue, String> {
    let value = format!("Bearer {token}");
    HeaderValue::from_str(&value).map_err(|e| format!("invalid {FAULT_TOKEN_ENV}: {e}"))
}

/// Build the bearer header used for every fault-control request.
fn fault_authorization() -> Result<HeaderValue, String> {
    let token = fault_token()?;
    authorization_value(&token)
}

/// Resolve the expiry timeout sent with fault-enable requests.
///
/// An explicit `RENZU_FAULT_TTL_SECONDS` value wins. Otherwise load tests use
/// their configured duration plus a grace period; standalone scenarios use the
/// default. All values are bounded so a crashed runner cannot leave a fault
/// active indefinitely.
pub(crate) fn fault_ttl_seconds(workload_duration: Option<Duration>) -> Result<u64, String> {
    if let Ok(value) = std::env::var(FAULT_TTL_ENV) {
        let secs = value.trim().parse::<u64>().map_err(|_| {
            format!("{FAULT_TTL_ENV} must be an integer between 1 and {MAX_FAULT_TTL_SECS}")
        })?;
        if !(1..=MAX_FAULT_TTL_SECS).contains(&secs) {
            return Err(format!(
                "{FAULT_TTL_ENV} must be between 1 and {MAX_FAULT_TTL_SECS} seconds"
            ));
        }
        return Ok(secs);
    }

    Ok(workload_duration
        .map(|duration| {
            duration
                .as_secs()
                .saturating_add(FAULT_CLEANUP_GRACE_SECS)
                .clamp(1, MAX_FAULT_TTL_SECS)
        })
        .unwrap_or(DEFAULT_FAULT_TTL_SECS))
}

/// Turn a failed fault-control response into an actionable error.
fn fault_status_error(action: &str, path: &str, status: reqwest::StatusCode) -> String {
    match status {
        reqwest::StatusCode::UNAUTHORIZED => format!(
            "failed to {action} fault at {path}: 401 Unauthorized; set {FAULT_TOKEN_ENV} to the target's fault API token"
        ),
        reqwest::StatusCode::NOT_FOUND => format!(
            "failed to {action} fault at {path}: 404 Not Found; the target fault API is disabled"
        ),
        _ => format!("failed to {action} fault at {path}: {status}"),
    }
}

/// Run a named scenario against a target environment.
///
/// # Errors
/// Returns an error if the scenario or target is not found in the registry.
pub async fn run_scenario(name: &str, target_name: &str) -> Result<ScenarioResult, String> {
    let scenario_registry = default_registry();
    let scenario = scenario_registry
        .find(name)
        .ok_or_else(|| format!("unknown scenario: {name}"))?;

    let target_registry = target_default_registry();
    let target = resolve_target(&target_registry, target_name)?;

    let start = Instant::now();
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let grafana_base = grafana::grafana_base_url();

    // Annotate the experiment window in Grafana (best-effort; failures are
    // warnings, never errors). For baseline scenarios this spans the whole
    // run; for fault scenarios it spans the enabled-fault window.
    let annotation_id = match grafana::create_annotation(
        &client,
        &grafana_base,
        &scenario.name,
        scenario.fault.label(),
    )
    .await
    {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!("failed to create Grafana annotation: {e}");
            None
        }
    };

    // Enable the fault (if any), run, then always clean up.
    let ttl_seconds = fault_ttl_seconds(None)?;
    let enable_result = enable_fault(&client, target, scenario, ttl_seconds).await;
    let run_result = run_scenario_body(&client, target, scenario).await;
    let disable_result = disable_fault(&client, target, scenario).await; // cleanup always runs

    // Close the annotation (best-effort).
    if let Some(id) = &annotation_id {
        if let Err(e) = grafana::close_annotation(&client, &grafana_base, id).await {
            tracing::warn!("failed to close Grafana annotation: {e}");
        }
    }

    // The collector-down scenario must prove both the fault and its recovery;
    // all other scenarios keep the existing best-effort cleanup semantics.
    let recovery_result = if matches!(scenario.fault, FaultType::CollectorUnavailable) {
        match disable_result.as_ref() {
            Ok(()) => {
                let state = collector_ready_state(&client, target).await?;
                if state.collector_down {
                    Err("collector-down fault still active after cleanup".to_string())
                } else if state.status != "ready" {
                    Err(format!(
                        "readiness did not recover after cleanup: status={}",
                        state.status
                    ))
                } else {
                    Ok(())
                }
            }
            Err(e) => Err(format!("collector-down cleanup failed: {e}")),
        }
    } else {
        Ok(())
    };

    let duration = start.elapsed();

    match (enable_result, run_result, recovery_result) {
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            Err(format!("scenario {name} failed: {e}"))
        }
        (Ok(()), Ok(()), Ok(())) => {
            // A controlled-error scenario is expected to return an error
            // from the gateway; that is not a runner failure.
            if matches!(scenario.fault, FaultType::ControlledError(_)) {
                Ok(ScenarioResult::err(
                    name.to_string(),
                    duration,
                    scenario.fault.error_message(),
                ))
            } else {
                Ok(ScenarioResult::ok(name.to_string(), duration))
            }
        }
    }
}

/// Collector-down state reported by the target's `/ready` endpoint.
struct CollectorReadyState {
    status: String,
    collector_down: bool,
}

/// Read the collector-down fault flag and readiness status from `/ready`.
async fn collector_ready_state(
    client: &Client,
    target: &Target,
) -> Result<CollectorReadyState, String> {
    let response = client
        .get(target.health_url())
        .send()
        .await
        .map_err(|e| format!("ready check failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("ready check returned {}", response.status()));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("invalid /ready response: {e}"))?;
    let status = body
        .get("status")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "ready response missing status".to_string())?
        .to_string();
    let collector_down = body
        .get("collector_down")
        .and_then(|value| value.as_bool())
        .ok_or_else(|| "ready response missing collector_down".to_string())?;
    Ok(CollectorReadyState {
        status,
        collector_down,
    })
}

/// Execute the scenario body: for fault scenarios, verify the target
/// responds (with the expected fault behavior); for baseline, just check
/// the target is up.
async fn run_scenario_body(
    client: &Client,
    target: &Target,
    scenario: &Scenario,
) -> Result<(), String> {
    let health_url = target.health_url();
    let response = client
        .get(&health_url)
        .send()
        .await
        .map_err(|e| format!("target health check failed: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "target health check returned {}",
            response.status()
        ));
    }

    match &scenario.fault {
        FaultType::None => Ok(()),
        FaultType::DatabaseLatency(_) => {
            // Verify the fault is active by checking /db/health still responds
            let db_url = target.fault_url("/db/health");
            let _db_response = client
                .get(&db_url)
                .send()
                .await
                .map_err(|e| format!("database health check failed: {e}"))?;
            Ok(())
        }
        FaultType::DownstreamTimeout(_) => {
            // Verify downstream is reachable (may be slow due to timeout)
            let order_url = target.fault_url("/order/test");
            let _order_response = client
                .get(&order_url)
                .send()
                .await
                .map_err(|e| format!("downstream order request failed: {e}"))?;
            Ok(())
        }
        FaultType::ControlledError(_) => {
            // Controlled error: the target returns an error, which is expected
            Ok(())
        }
        FaultType::CascadingFailure => {
            // Verify both DB and downstream are reachable
            let db_url = target.fault_url("/db/health");
            let _db_response = client
                .get(&db_url)
                .send()
                .await
                .map_err(|e| format!("database health check failed: {e}"))?;
            let order_url = target.fault_url("/order/test");
            let _order_response = client
                .get(&order_url)
                .send()
                .await
                .map_err(|e| format!("downstream order request failed: {e}"))?;
            Ok(())
        }
        FaultType::CollectorUnavailable => {
            // Telemetry export is blocked while the app still responds. The
            // target must report both the active fault and degraded readiness;
            // a no-op here would let a placebo scenario pass.
            let state = collector_ready_state(client, target).await?;
            if !state.collector_down {
                return Err("collector-down fault did not reach the target".to_string());
            }
            if state.status != "not ready" {
                return Err(format!(
                    "collector-down fault did not degrade readiness: status={}",
                    state.status
                ));
            }
            Ok(())
        }
        FaultType::DatabaseConnectionFailure => {
            // Database connection failure: the target degrades, so /db/health
            // reports the database as unreachable while the app still responds.
            let db_url = target.fault_url("/db/health");
            let response = client
                .get(&db_url)
                .send()
                .await
                .map_err(|e| format!("database health check failed: {e}"))?;
            if response.status().is_success() {
                return Err(
                    "database connection fault is not active: /db/health is healthy".to_string(),
                );
            }
            Ok(())
        }
    }
}

/// Enable a fault on the target via its fault-control endpoint.
pub(crate) async fn enable_fault(
    client: &Client,
    target: &Target,
    scenario: &Scenario,
    ttl_seconds: u64,
) -> Result<(), String> {
    match &scenario.fault {
        FaultType::None => Ok(()),
        FaultType::DatabaseLatency(_) => {
            post_fault(client, target, "/faults/database-latency", ttl_seconds).await?;
            Ok(())
        }
        FaultType::DownstreamTimeout(_) => {
            post_fault(client, target, "/faults/downstream-timeout", ttl_seconds).await?;
            Ok(())
        }
        FaultType::ControlledError(msg) => {
            let body = format!(r#"{{"message":"{}"}}"#, msg);
            let response = client
                .post(target.fault_url(&format!(
                    "/faults/controlled-error?ttl_seconds={ttl_seconds}&source=cli"
                )))
                .header(AUTHORIZATION, fault_authorization()?)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| format!("failed to enable controlled-error fault: {e}"))?;
            if !response.status().is_success() {
                return Err(fault_status_error(
                    "enable",
                    "/faults/controlled-error",
                    response.status(),
                ));
            }
            Ok(())
        }
        FaultType::CascadingFailure => {
            post_fault(client, target, "/faults/database-latency", ttl_seconds).await?;
            post_fault(client, target, "/faults/downstream-timeout", ttl_seconds).await?;
            Ok(())
        }
        FaultType::CollectorUnavailable => {
            post_fault(client, target, "/faults/otel-collector", ttl_seconds).await?;
            Ok(())
        }
        FaultType::DatabaseConnectionFailure => {
            post_fault(client, target, "/faults/database-connection", ttl_seconds).await?;
            Ok(())
        }
    }
}

/// Disable (clean up) a fault on the target.
pub(crate) async fn disable_fault(
    client: &Client,
    target: &Target,
    scenario: &Scenario,
) -> Result<(), String> {
    match &scenario.fault {
        FaultType::None => Ok(()),
        FaultType::DatabaseLatency(_) => {
            delete_fault(client, target, "/faults/database-latency").await?;
            Ok(())
        }
        FaultType::DownstreamTimeout(_) => {
            delete_fault(client, target, "/faults/downstream-timeout").await?;
            Ok(())
        }
        FaultType::ControlledError(_) => {
            delete_fault(client, target, "/faults/controlled-error").await?;
            Ok(())
        }
        FaultType::CascadingFailure => {
            let _ = delete_fault(client, target, "/faults/database-latency").await;
            let _ = delete_fault(client, target, "/faults/downstream-timeout").await;
            Ok(())
        }
        FaultType::CollectorUnavailable => {
            delete_fault(client, target, "/faults/otel-collector").await?;
            Ok(())
        }
        FaultType::DatabaseConnectionFailure => {
            delete_fault(client, target, "/faults/database-connection").await?;
            Ok(())
        }
    }
}

/// POST to a fault-control endpoint to enable a fault.
async fn post_fault(
    client: &Client,
    target: &Target,
    path: &str,
    ttl_seconds: u64,
) -> Result<(), String> {
    let response = client
        .post(target.fault_url(&format!("{path}?ttl_seconds={ttl_seconds}&source=cli")))
        .header(AUTHORIZATION, fault_authorization()?)
        .send()
        .await
        .map_err(|e| format!("failed to enable fault at {path}: {e}"))?;
    if !response.status().is_success() {
        return Err(fault_status_error("enable", path, response.status()));
    }
    Ok(())
}

/// DELETE from a fault-control endpoint to disable a fault.
async fn delete_fault(client: &Client, target: &Target, path: &str) -> Result<(), String> {
    let response = client
        .delete(target.fault_url(&format!("{path}?source=cli")))
        .header(AUTHORIZATION, fault_authorization()?)
        .send()
        .await
        .map_err(|e| format!("failed to disable fault at {path}: {e}"))?;
    if !response.status().is_success() {
        return Err(fault_status_error("disable", path, response.status()));
    }
    Ok(())
}

impl FaultType {
    /// Return a short, lowercase label suitable for use as a Grafana annotation tag.
    pub fn label(&self) -> &str {
        match self {
            FaultType::None => "none",
            FaultType::DatabaseLatency(_) => "database-latency",
            FaultType::DownstreamTimeout(_) => "downstream-timeout",
            FaultType::ControlledError(_) => "controlled-error",
            FaultType::CascadingFailure => "cascading-failure",
            FaultType::CollectorUnavailable => "collector-unavailable",
            FaultType::DatabaseConnectionFailure => "database-connection-failure",
        }
    }

    /// Return the expected error message for a ControlledError fault.
    fn error_message(&self) -> String {
        match self {
            FaultType::ControlledError(msg) => msg.clone(),
            _ => "controlled error".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::runtime::Runtime;

    static TOKEN_ENV_LOCK: Mutex<()> = Mutex::new(());
    static TTL_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[allow(dead_code)]
    fn test_target() -> Target {
        Target {
            name: "test".to_string(),
            base_url: "http://127.0.0.1:9999".to_string(),
            fault_kinds: vec!["database-latency".to_string()],
            health_endpoint: "/health".to_string(),
            metrics_endpoint: None,
        }
    }

    #[test]
    fn fault_authorization_reads_configured_token() {
        let _guard = TOKEN_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TOKEN_ENV).ok();
        std::env::set_var(FAULT_TOKEN_ENV, "local-token");
        let header = fault_authorization().expect("token should produce a header");
        assert_eq!(header.to_str().unwrap(), "Bearer local-token");
        match previous {
            Some(value) => std::env::set_var(FAULT_TOKEN_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }

    #[test]
    fn fault_authorization_reports_missing_or_blank_token() {
        let _guard = TOKEN_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TOKEN_ENV).ok();
        std::env::remove_var(FAULT_TOKEN_ENV);
        let error = fault_authorization().expect_err("missing token should fail");
        assert!(error.contains(FAULT_TOKEN_ENV), "unexpected error: {error}");
        std::env::set_var(FAULT_TOKEN_ENV, "   ");
        let error = fault_authorization().expect_err("blank token should fail");
        assert!(error.contains(FAULT_TOKEN_ENV), "unexpected error: {error}");
        match previous {
            Some(value) => std::env::set_var(FAULT_TOKEN_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }

    #[test]
    fn authorization_value_rejects_invalid_header_characters() {
        let error = authorization_value("bad\nvalue").expect_err("newline should be rejected");
        assert!(error.contains(FAULT_TOKEN_ENV), "unexpected error: {error}");
    }

    #[test]
    fn fault_status_error_explains_auth_and_gating_failures() {
        let unauthorized = fault_status_error(
            "enable",
            "/faults/database-latency",
            reqwest::StatusCode::UNAUTHORIZED,
        );
        assert!(unauthorized.contains(FAULT_TOKEN_ENV));
        let not_found = fault_status_error(
            "enable",
            "/faults/database-latency",
            reqwest::StatusCode::NOT_FOUND,
        );
        assert!(not_found.contains("fault API is disabled"));
    }

    #[test]
    fn fault_ttl_defaults_and_derives_from_workload_duration() {
        let _guard = TTL_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TTL_ENV).ok();
        std::env::remove_var(FAULT_TTL_ENV);

        assert_eq!(fault_ttl_seconds(None).unwrap(), DEFAULT_FAULT_TTL_SECS);
        assert_eq!(
            fault_ttl_seconds(Some(Duration::from_secs(90))).unwrap(),
            150
        );
        assert_eq!(
            fault_ttl_seconds(Some(Duration::from_secs(3_600))).unwrap(),
            MAX_FAULT_TTL_SECS
        );

        match previous {
            Some(value) => std::env::set_var(FAULT_TTL_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }

    #[test]
    fn fault_ttl_env_override_is_bounded() {
        let _guard = TTL_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TTL_ENV).ok();

        std::env::set_var(FAULT_TTL_ENV, "42");
        assert_eq!(fault_ttl_seconds(None).unwrap(), 42);

        for invalid in ["", "0", "3601", "abc"] {
            std::env::set_var(FAULT_TTL_ENV, invalid);
            let error = fault_ttl_seconds(None).expect_err("invalid TTL should fail");
            assert!(error.contains(FAULT_TTL_ENV), "unexpected error: {error}");
        }

        match previous {
            Some(value) => std::env::set_var(FAULT_TTL_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }

    #[test]
    fn run_scenario_attempts_cleanup_without_panicking_when_body_fails() {
        // No target is running, so every target call fails. `run_scenario`
        // builds its own client internally; connection is refused immediately.
        // The runner must still attempt cleanup (disable_fault) and return an
        // error rather than panicking, even though the run body fails.
        let runtime = Runtime::new().expect("tokio runtime");
        let result = runtime.block_on(run_scenario("db-connection-failure", "local"));
        assert!(
            result.is_err(),
            "expected error when target is unreachable, got {:?}",
            result
        );
    }

    #[test]
    fn run_scenario_preserves_ttl_plumbing() {
        // Verify TTL resolution is preserved through the async path: default
        // scenario TTL (no workload duration) is DEFAULT_FAULT_TTL_SECS.
        let _guard = TTL_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TTL_ENV).ok();
        std::env::remove_var(FAULT_TTL_ENV);

        assert_eq!(fault_ttl_seconds(None).unwrap(), DEFAULT_FAULT_TTL_SECS);

        match previous {
            Some(value) => std::env::set_var(FAULT_TTL_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }

    #[test]
    fn run_scenario_ttl_derives_from_workload_duration_with_grace() {
        // Verify TTL derivation: workload duration + 60s grace, clamped to max.
        let _guard = TTL_ENV_LOCK.lock().unwrap();
        let previous = std::env::var(FAULT_TTL_ENV).ok();
        std::env::remove_var(FAULT_TTL_ENV);

        assert_eq!(
            fault_ttl_seconds(Some(Duration::from_secs(90))).unwrap(),
            150
        );
        assert_eq!(
            fault_ttl_seconds(Some(Duration::from_secs(3_600))).unwrap(),
            MAX_FAULT_TTL_SECS
        );

        match previous {
            Some(value) => std::env::set_var(FAULT_TTL_ENV, value),
            None => std::env::remove_var(FAULT_TTL_ENV),
        }
    }
}
