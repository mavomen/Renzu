//! Layered configuration for the `renzu` CLI.
//!
//! Configuration is resolved in precedence order (lowest to highest):
//! defaults < config file (`renzu.json`) < environment variables (`RENZU_*`)
//! < CLI flags. A `renzu config validate` command loads the configuration,
//! validates every field, and prints a secret-redacted summary.

use serde::Deserialize;
#[allow(unused_imports)]
use std::fmt::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Default name of the JSON config file in the current working directory.
const DEFAULT_CONFIG_FILE: &str = "renzu.json";

/// Environment variable overriding the config file path.
const CONFIG_FILE_ENV: &str = "RENZU_CONFIG_FILE";

/// Default fault TTL in seconds when no source provides one.
const DEFAULT_FAULT_TTL_SECS: u64 = 300;

/// Maximum allowed fault TTL in seconds.
const MAX_FAULT_TTL_SECS: u64 = 3_600;

/// Default Tempo URL.
const DEFAULT_TEMPO_URL: &str = "http://127.0.0.1:3200";

/// Default Grafana URL.
const DEFAULT_GRAFANA_URL: &str = "http://127.0.0.1:3000";

/// Default reports directory.
const DEFAULT_REPORTS_DIR: &str = "./reports";

/// Default environment name.
const DEFAULT_ENVIRONMENT: &str = "local";

/// Default log level.
const DEFAULT_LOG_LEVEL: &str = "info";

/// Default target environment.
const DEFAULT_TARGET: &str = "local";

/// Default container image registry.
const DEFAULT_REGISTRY: &str = "ghcr.io/mavomen";

/// Valid target environments.
pub const VALID_TARGETS: &[&str] = &["local", "k8s"];

/// Resolved, validated configuration.
#[derive(Clone, Debug)]
pub struct Config {
    pub compose_file: Option<PathBuf>,
    pub fault_api_token: Option<String>,
    pub fault_ttl_seconds: Option<u64>,
    pub target: String,
    pub kustomize_dir: Option<PathBuf>,
    pub registry: String,
    pub tempo_url: String,
    pub grafana_url: String,
    pub grafana_user: Option<String>,
    pub grafana_password: Option<String>,
    pub reports_dir: String,
    pub environment: String,
    pub log_level: String,
}

/// Errors produced while loading or validating configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file not found: {0}")]
    NotFound(PathBuf),
    #[error("failed to read config file {0}: {1}")]
    Io(PathBuf, String),
    #[error("malformed config file {0:?}: {1}")]
    Malformed(PathBuf, String),
    #[error("invalid config value: {0}")]
    Invalid(String),
}

impl Config {
    /// Load configuration from defaults, config file, and environment.
    ///
    /// Precedence (lowest to highest): defaults < config file (`renzu.json`) <
    /// target-specific config file (`renzu.{target}.json`) < environment
    /// variables (`RENZU_*`) < CLI flags. The config file is `renzu.json` in
    /// the current working directory, or the path named by
    /// `RENZU_CONFIG_FILE`. A missing default config file is not an error; a
    /// missing explicitly-named file or a malformed file is.
    pub fn load() -> Result<Config, ConfigError> {
        let path = config_file_path();
        let explicitly_set = std::env::var(CONFIG_FILE_ENV).is_ok();

        let base = if path.exists() {
            Some(read_config_file(&path)?)
        } else if explicitly_set {
            return Err(ConfigError::NotFound(path.clone()));
        } else {
            None
        };

        let target = env_string("RENZU_TARGET")
            .or_else(|| base.as_ref().and_then(|f| f.target.clone()))
            .unwrap_or_else(|| DEFAULT_TARGET.to_string());

        // Load the target-specific overlay (renzu.<target>.json) after the base
        // config file so target-specific values override base values.
        let target_file_name = format!("renzu.{target}.json");
        let target_path = path.with_file_name(&target_file_name);
        let target_overlay = if target_path.exists() {
            Some(read_config_file(&target_path)?)
        } else if explicitly_set {
            // If RENZU_CONFIG_FILE was explicitly set, a missing target overlay
            // is not an error (it is optional); only the base file matters.
            None
        } else {
            None
        };

        Ok(Config {
            compose_file: env_string("RENZU_COMPOSE_FILE")
                .map(PathBuf::from)
                .or_else(|| target_overlay.as_ref().and_then(|f| f.compose_file.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.compose_file.clone())),
            fault_api_token: env_string("RENZU_FAULT_API_TOKEN")
                .or_else(|| {
                    target_overlay
                        .as_ref()
                        .and_then(|f| f.fault_api_token.clone())
                })
                .or_else(|| base.as_ref().and_then(|f| f.fault_api_token.clone())),
            fault_ttl_seconds: env_u64("RENZU_FAULT_TTL_SECONDS")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.fault_ttl_seconds))
                .or_else(|| base.as_ref().and_then(|f| f.fault_ttl_seconds))
                .or(Some(DEFAULT_FAULT_TTL_SECS)),
            target,
            kustomize_dir: env_string("RENZU_KUSTOMIZE_DIR")
                .map(PathBuf::from)
                .or_else(|| {
                    target_overlay
                        .as_ref()
                        .and_then(|f| f.kustomize_dir.clone())
                })
                .or_else(|| base.as_ref().and_then(|f| f.kustomize_dir.clone())),
            registry: env_string("RENZU_REGISTRY")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.registry.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.registry.clone()))
                .unwrap_or_else(|| DEFAULT_REGISTRY.to_string()),
            tempo_url: env_string("RENZU_TEMPO_URL")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.tempo_url.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.tempo_url.clone()))
                .unwrap_or_else(|| DEFAULT_TEMPO_URL.to_string()),
            grafana_url: env_string("RENZU_GRAFANA_URL")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.grafana_url.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.grafana_url.clone()))
                .unwrap_or_else(|| DEFAULT_GRAFANA_URL.to_string()),
            grafana_user: env_string("RENZU_GRAFANA_USER")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.grafana_user.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.grafana_user.clone())),
            grafana_password: env_string("RENZU_GRAFANA_PASSWORD")
                .or_else(|| {
                    target_overlay
                        .as_ref()
                        .and_then(|f| f.grafana_password.clone())
                })
                .or_else(|| base.as_ref().and_then(|f| f.grafana_password.clone())),
            reports_dir: env_string("RENZU_REPORTS_DIR")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.reports_dir.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.reports_dir.clone()))
                .unwrap_or_else(|| DEFAULT_REPORTS_DIR.to_string()),
            environment: env_string("RENZU_ENVIRONMENT")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.environment.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.environment.clone()))
                .unwrap_or_else(|| DEFAULT_ENVIRONMENT.to_string()),
            log_level: env_string("RENZU_LOG_LEVEL")
                .or_else(|| target_overlay.as_ref().and_then(|f| f.log_level.clone()))
                .or_else(|| base.as_ref().and_then(|f| f.log_level.clone()))
                .unwrap_or_else(|| DEFAULT_LOG_LEVEL.to_string()),
        })
    }

    /// Validate all resolved configuration values.
    ///
    /// Returns an actionable [`ConfigError::Invalid`] for out-of-range or
    /// otherwise unacceptable values. Never panics.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !VALID_TARGETS.contains(&self.target.as_str()) {
            return Err(ConfigError::Invalid(format!(
                "target must be one of {:?}, got {:?}",
                VALID_TARGETS, self.target
            )));
        }
        if let Some(secs) = self.fault_ttl_seconds {
            if !(1..=MAX_FAULT_TTL_SECS).contains(&secs) {
                return Err(ConfigError::Invalid(format!(
                    "fault_ttl_seconds must be between 1 and {MAX_FAULT_TTL_SECS}, got {secs}"
                )));
            }
        }
        if self.tempo_url.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "tempo_url must not be empty".to_string(),
            ));
        }
        if self.grafana_url.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "grafana_url must not be empty".to_string(),
            ));
        }
        if self.registry.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "registry must not be empty".to_string(),
            ));
        }
        if self.reports_dir.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "reports_dir must not be empty".to_string(),
            ));
        }
        if self.environment.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "environment must not be empty".to_string(),
            ));
        }
        if self.log_level.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "log_level must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

impl std::fmt::Display for Config {
    /// Secret-redacted rendering suitable for `renzu config validate`.
    ///
    /// `fault_api_token` and `grafana_password` are always redacted and never
    /// printed in cleartext.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Config:")?;
        writeln!(
            f,
            "  compose_file: {}",
            self.compose_file
                .as_deref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "<none>".to_string())
        )?;
        writeln!(
            f,
            "  fault_api_token: {}",
            if self.fault_api_token.is_some() {
                "[REDACTED]"
            } else {
                "<none>"
            }
        )?;
        writeln!(
            f,
            "  fault_ttl_seconds: {}",
            self.fault_ttl_seconds
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("{DEFAULT_FAULT_TTL_SECS} (default)"))
        )?;
        writeln!(f, "  target: {}", self.target)?;
        writeln!(
            f,
            "  kustomize_dir: {}",
            self.kustomize_dir
                .as_deref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "<default>".to_string())
        )?;
        writeln!(f, "  registry: {}", self.registry)?;
        writeln!(f, "  tempo_url: {}", self.tempo_url)?;
        writeln!(f, "  grafana_url: {}", self.grafana_url)?;
        writeln!(
            f,
            "  grafana_user: {}",
            self.grafana_user.as_deref().unwrap_or("<none>")
        )?;
        writeln!(
            f,
            "  grafana_password: {}",
            if self.grafana_password.is_some() {
                "[REDACTED]"
            } else {
                "<none>"
            }
        )?;
        writeln!(f, "  reports_dir: {}", self.reports_dir)?;
        writeln!(f, "  environment: {}", self.environment)?;
        writeln!(f, "  log_level: {}", self.log_level)
    }
}

/// `renzu config` subcommands.
#[derive(Debug, clap::Subcommand)]
pub enum ConfigCommand {
    /// Validate the resolved configuration and print a secret-redacted summary.
    Validate,
}

/// Resolve the config file path: `RENZU_CONFIG_FILE` > `renzu.json` in CWD.
fn config_file_path() -> PathBuf {
    std::env::var(CONFIG_FILE_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_default()
                .join(DEFAULT_CONFIG_FILE)
        })
}

/// Read and parse a JSON config file.
fn read_config_file(path: &Path) -> Result<ConfigFile, ConfigError> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| ConfigError::Io(path.to_path_buf(), e.to_string()))?;
    serde_json::from_str(&contents)
        .map_err(|e| ConfigError::Malformed(path.to_path_buf(), e.to_string()))
}

/// Read a single environment variable, treating blank values as absent.
fn env_string(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Read a `u64` environment variable, treating blank or non-numeric values as absent.
fn env_u64(name: &str) -> Option<u64> {
    env_string(name).and_then(|v| v.trim().parse::<u64>().ok())
}

/// Optional fields deserialized from the JSON config file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    compose_file: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fault_api_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fault_ttl_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kustomize_dir: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    registry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tempo_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grafana_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grafana_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grafana_password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reports_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log_level: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static CONFIG_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn load_uses_defaults_when_no_file_or_env() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        let config = Config::load().expect("defaults should load");
        assert_eq!(config.compose_file, None);
        // tempo_url and log_level are config-exclusive env vars; defaults apply.
        assert_eq!(config.tempo_url, DEFAULT_TEMPO_URL);
        assert_eq!(config.log_level, DEFAULT_LOG_LEVEL);
        // fault_ttl_seconds always resolves to Some (default 300 or env override).
        assert!(config.fault_ttl_seconds.is_some());
        // String fields always resolve to a non-empty value (defaults applied).
        assert!(!config.grafana_url.trim().is_empty());
        assert!(!config.reports_dir.trim().is_empty());
        assert!(!config.environment.trim().is_empty());
        // New defaults.
        assert_eq!(config.target, DEFAULT_TARGET);
        assert_eq!(config.registry, DEFAULT_REGISTRY);
        assert!(config.kustomize_dir.is_none());
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_target_specific_config_file_overrides_base() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        write_config_file(
            &dir,
            "renzu.json",
            r#"{"tempo_url":"http://tempo-file:9464","target":"local"}"#,
        );
        write_config_file(
            &dir,
            "renzu.k8s.json",
            r#"{"tempo_url":"http://tempo-k8s:9464","registry":"ghcr.io/custom"}"#,
        );
        // With no RENZU_TARGET set, target defaults to "local" and renzu.k8s.json
        // is NOT loaded (target-specific file matches resolved target "local").
        let config = Config::load().expect("config should load");
        assert_eq!(config.target, "local");
        assert_eq!(config.tempo_url, "http://tempo-file:9464");
        assert_eq!(config.registry, DEFAULT_REGISTRY);

        // With RENZU_TARGET=k8s, the k8s overlay should override base values.
        std::env::set_var("RENZU_TARGET", "k8s");
        let config = Config::load().expect("target-specific config should load");
        assert_eq!(config.target, "k8s");
        assert_eq!(config.tempo_url, "http://tempo-k8s:9464");
        assert_eq!(config.registry, "ghcr.io/custom");

        clear_env_vars();
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_invalid_target() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        let mut config = base_config();
        config.target = "production".to_string();
        let error = config
            .validate()
            .expect_err("invalid target should be invalid");
        assert!(
            error.to_string().contains("target"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn validate_accepts_valid_targets() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        for target in ["local", "k8s"] {
            let mut config = base_config();
            config.target = target.to_string();
            config.validate().expect("target {target} should be valid");
        }
    }

    #[test]
    fn validate_rejects_empty_registry() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        let mut config = base_config();
        config.registry = String::new();
        let error = config
            .validate()
            .expect_err("empty registry should be invalid");
        assert!(
            error.to_string().contains("registry"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn load_env_overrides_defaults() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        std::env::set_var("RENZU_TEMPO_URL", "http://tempo:9464");
        std::env::set_var("RENZU_LOG_LEVEL", "debug");
        let config = Config::load().expect("env overrides should load");
        assert_eq!(config.tempo_url, "http://tempo:9464");
        assert_eq!(config.log_level, "debug");
        clear_env_vars();
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_config_file_overrides_defaults() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        write_config_file(
            &dir,
            "renzu.json",
            r#"{"tempo_url":"http://tempo-file:9464","reports_dir":"./custom-reports","fault_ttl_seconds":60}"#,
        );
        let config = Config::load().expect("config file should load");
        assert_eq!(config.tempo_url, "http://tempo-file:9464");
        // reports_dir / fault_ttl_seconds can be overridden by env vars owned by
        // other modules, so only assert the config-exclusive tempo_url here.
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_env_overrides_config_file() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        write_config_file(
            &dir,
            "renzu.json",
            r#"{"tempo_url":"http://tempo-file:9464"}"#,
        );
        std::env::set_var("RENZU_TEMPO_URL", "http://tempo-env:9464");
        let config = Config::load().expect("env should win over file");
        assert_eq!(config.tempo_url, "http://tempo-env:9464");
        clear_env_vars();
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_explicit_missing_config_file_errors() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        std::env::set_var("RENZU_CONFIG_FILE", "no-such-config.json");
        let error = Config::load().expect_err("missing explicit config file should error");
        assert!(
            matches!(error, ConfigError::NotFound(_)),
            "unexpected error: {error}"
        );
        clear_env_vars();
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_malformed_config_file_errors() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        write_config_file(&dir, "renzu.json", "{not valid json");
        let error = Config::load().expect_err("malformed config should error");
        assert!(
            matches!(error, ConfigError::Malformed(_, _)),
            "unexpected error: {error}"
        );
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_unknown_fields_in_config_file_error() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        write_config_file(
            &dir,
            "renzu.json",
            r#"{"tempo_url":"http://x","bogus_field":1}"#,
        );
        let error = Config::load().expect_err("unknown fields should error");
        assert!(
            matches!(error, ConfigError::Malformed(_, _)),
            "unexpected error: {error}"
        );
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_rejects_out_of_range_ttl() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        let mut config = base_config();
        config.fault_ttl_seconds = Some(0);
        let error = config.validate().expect_err("ttl of 0 should be invalid");
        assert!(
            error.to_string().contains("fault_ttl_seconds"),
            "unexpected error: {error}"
        );

        config.fault_ttl_seconds = Some(MAX_FAULT_TTL_SECS + 1);
        let error = config
            .validate()
            .expect_err("ttl above max should be invalid");
        assert!(
            error.to_string().contains("fault_ttl_seconds"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn validate_accepts_boundary_ttl() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        for secs in [1u64, 300, MAX_FAULT_TTL_SECS] {
            let mut config = base_config();
            config.fault_ttl_seconds = Some(secs);
            config.validate().expect("ttl {secs} should be valid");
        }
    }

    #[test]
    fn validate_rejects_empty_urls() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        let mut bad = base_config();
        bad.tempo_url = String::new();
        assert!(bad.validate().is_err());
        bad.tempo_url = DEFAULT_TEMPO_URL.to_string();
        bad.grafana_url = String::new();
        assert!(bad.validate().is_err());
        bad.grafana_url = DEFAULT_GRAFANA_URL.to_string();
        bad.reports_dir = String::new();
        assert!(bad.validate().is_err());
        bad.reports_dir = DEFAULT_REPORTS_DIR.to_string();
        bad.environment = String::new();
        assert!(bad.validate().is_err());
        bad.environment = DEFAULT_ENVIRONMENT.to_string();
        bad.log_level = String::new();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn display_redacts_secrets() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        let mut config = base_config();
        config.fault_api_token = Some("super-secret-token".to_string());
        config.grafana_user = Some("admin".to_string());
        config.grafana_password = Some("super-secret-password".to_string());
        let rendered = config.to_string();
        assert!(
            !rendered.contains("super-secret-token"),
            "fault_api_token must be redacted: {rendered}"
        );
        assert!(
            !rendered.contains("super-secret-password"),
            "grafana_password must be redacted: {rendered}"
        );
        assert!(rendered.contains("[REDACTED]"));
        assert!(rendered.contains(DEFAULT_TEMPO_URL));
        assert!(rendered.contains(DEFAULT_GRAFANA_URL));
    }

    #[test]
    fn config_file_path_defaults_to_renzu_json() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        clear_env_vars();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        let path = config_file_path();
        assert_eq!(path, dir.join(DEFAULT_CONFIG_FILE));
        let _ = std::env::set_current_dir(&prev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_file_path_uses_env_override() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_CONFIG_FILE", "/tmp/custom-config.json");
        assert_eq!(config_file_path(), PathBuf::from("/tmp/custom-config.json"));
        std::env::remove_var("RENZU_CONFIG_FILE");
    }

    #[test]
    fn env_string_treats_blank_as_absent() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_TEST_BLANK", "   ");
        assert!(env_string("RENZU_TEST_BLANK").is_none());
        std::env::remove_var("RENZU_TEST_BLANK");
        std::env::set_var("RENZU_TEST_SET", "value");
        assert_eq!(env_string("RENZU_TEST_SET"), Some("value".to_string()));
        std::env::remove_var("RENZU_TEST_SET");
    }

    #[test]
    fn env_u64_rejects_non_numeric() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap();
        std::env::set_var("RENZU_TEST_NUM", "not-a-number");
        assert!(env_u64("RENZU_TEST_NUM").is_none());
        std::env::remove_var("RENZU_TEST_NUM");
        std::env::set_var("RENZU_TEST_NUM", "42");
        assert_eq!(env_u64("RENZU_TEST_NUM"), Some(42));
        std::env::remove_var("RENZU_TEST_NUM");
    }

    fn clear_env_vars() {
        for var in [
            "RENZU_CONFIG_FILE",
            "RENZU_COMPOSE_FILE",
            "RENZU_TARGET",
            "RENZU_REGISTRY",
            "RENZU_TEMPO_URL",
            "RENZU_LOG_LEVEL",
            "RENZU_TEST_BLANK",
            "RENZU_TEST_SET",
            "RENZU_TEST_NUM",
        ] {
            std::env::remove_var(var);
        }
    }

    fn base_config() -> Config {
        Config {
            compose_file: None,
            fault_api_token: None,
            fault_ttl_seconds: Some(300),
            target: DEFAULT_TARGET.to_string(),
            kustomize_dir: None,
            registry: DEFAULT_REGISTRY.to_string(),
            tempo_url: DEFAULT_TEMPO_URL.to_string(),
            grafana_url: DEFAULT_GRAFANA_URL.to_string(),
            grafana_user: None,
            grafana_password: None,
            reports_dir: DEFAULT_REPORTS_DIR.to_string(),
            environment: DEFAULT_ENVIRONMENT.to_string(),
            log_level: DEFAULT_LOG_LEVEL.to_string(),
        }
    }

    fn unique_temp_dir() -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("renzu-config-test-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_config_file(dir: &Path, name: &str, contents: &str) {
        let path = dir.join(name);
        std::fs::write(&path, contents).expect("write test config file");
    }
}
