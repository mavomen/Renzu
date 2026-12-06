//! Target configuration for pluggable fault-injection targets.
//!
//! A `Target` describes how to reach a service that exposes the fault-control
//! API (see `docs/fault-control-api.md`). The runner resolves faults through
//! a target instead of a hardcoded gateway URL, so new targets can be added
//! without changing runner code.

use serde::{Deserialize, Serialize};

/// A target service that can receive fault-injection requests.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Target {
    /// Short, unique target name (used on the command line).
    pub name: String,
    /// Base URL of the fault-control API (e.g. `http://127.0.0.1:8080`).
    pub base_url: String,
    /// Fault kinds this target supports.
    pub fault_kinds: Vec<String>,
    /// Health check path relative to `base_url`.
    pub health_endpoint: String,
    /// Optional metrics endpoint path relative to `base_url`.
    pub metrics_endpoint: Option<String>,
}

/// Registry of all known targets.
#[derive(Clone, Debug, Default)]
pub struct TargetRegistry {
    targets: Vec<Target>,
}

impl TargetRegistry {
    /// Create a new registry containing only the default local gateway target.
    pub fn new() -> Self {
        Self {
            targets: vec![Target {
                name: "local".to_string(),
                base_url: "http://127.0.0.1:8080".to_string(),
                fault_kinds: vec![
                    "database-latency".to_string(),
                    "downstream-timeout".to_string(),
                    "controlled-error".to_string(),
                    "otel-collector".to_string(),
                    "database-connection".to_string(),
                ],
                health_endpoint: "/health".to_string(),
                metrics_endpoint: None,
            }],
        }
    }

    /// Return an immutable slice of all registered targets.
    #[allow(dead_code)]
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// Look up a target by name.
    pub fn find(&self, name: &str) -> Option<&Target> {
        self.targets.iter().find(|t| t.name == name)
    }

    /// Return the default target (the first registered target).
    #[allow(dead_code)]
    pub fn default(&self) -> Option<&Target> {
        self.targets.first()
    }
}

/// Return the default registry of built-in targets.
pub fn default_registry() -> TargetRegistry {
    TargetRegistry::new()
}

impl Target {
    /// Build the full fault-control URL for a fault kind.
    pub fn fault_url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    /// Build the full health check URL.
    pub fn health_url(&self) -> String {
        format!("{}{}", self.base_url, self.health_endpoint)
    }
}

/// Look up a target name and return its configuration, or an error message.
pub fn resolve_target<'a>(
    registry: &'a TargetRegistry,
    name: &'a str,
) -> Result<&'a Target, String> {
    registry
        .find(name)
        .ok_or_else(|| format!("unknown target: {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_registry_contains_local_target() {
        let registry = default_registry();
        let target = registry.default().expect("default target should exist");
        assert_eq!(target.name, "local");
        assert_eq!(target.base_url, "http://127.0.0.1:8080");
    }

    #[test]
    fn default_registry_exposes_all_fault_kinds() {
        let registry = default_registry();
        let target = registry.default().expect("default target should exist");
        assert!(target.fault_kinds.contains(&"database-latency".to_string()));
        assert!(target
            .fault_kinds
            .contains(&"downstream-timeout".to_string()));
        assert!(target.fault_kinds.contains(&"controlled-error".to_string()));
        assert!(target.fault_kinds.contains(&"otel-collector".to_string()));
        assert!(target
            .fault_kinds
            .contains(&"database-connection".to_string()));
    }

    #[test]
    fn find_returns_target_by_name() {
        let registry = default_registry();
        let target = registry
            .find("local")
            .expect("local target should be found");
        assert_eq!(target.base_url, "http://127.0.0.1:8080");
    }

    #[test]
    fn find_returns_none_for_unknown_target() {
        let registry = default_registry();
        assert!(registry.find("nonexistent").is_none());
    }

    #[test]
    fn fault_url_builds_full_path() {
        let registry = default_registry();
        let target = registry.default().expect("default target should exist");
        assert_eq!(
            target.fault_url("/faults/database-latency"),
            "http://127.0.0.1:8080/faults/database-latency"
        );
    }

    #[test]
    fn resolve_target_errors_for_unknown_name() {
        let registry = default_registry();
        let error =
            resolve_target(&registry, "production").expect_err("unknown target should fail");
        assert!(error.contains("unknown target: production"));
    }
}
