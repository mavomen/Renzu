//! `renzu` command-line application.
//!
//! Provides `clap`-based argument parsing, top-level help, command and
//! error-handling conventions, and stable exit codes. `up`, `status`, and
//! `down` drive the local observability environment (`compose.yaml` plus the
//! opt-in `compose.local.yaml` overlay) through `docker compose`; `scenario`
//! and `load-test` drive fault-injection
//! experiments; `report` reads a saved experiment report from disk; `compare`
//! compares two saved experiment reports and prints metric deltas.

mod compare;
mod config;
mod diagnose;
mod grafana;
mod loadgen;
mod overhead;
mod profile;
mod report;
mod scenarios;
mod sli;
mod slo;
mod target;
pub mod telemetry;

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

use clap::Parser;
use clap::Subcommand;
use rand::{distributions::Alphanumeric, Rng};
use thiserror::Error;
use tokio::runtime::Runtime;

/// Top-level `renzu` command.
#[derive(Debug, Parser)]
#[command(name = "renzu")]
#[command(about = "Renzu developer CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Available `renzu` subcommands.
///
/// Every planned subcommand is listed as a variant so `--help` surfaces
/// the full command surface immediately. `scenario` was implemented by
/// F-016, `load-test` by F-017, `report` by F-018, and `compare` by F-020.
#[derive(Debug, Subcommand)]
enum Command {
    /// Bring up the local observability environment.
    Up {
        /// Target environment: `local` (Docker Compose) or `k8s`
        /// (Kubernetes via Kustomize).
        #[arg(long, default_value = "local")]
        target: String,
        /// Path to the compose file.
        ///
        /// Defaults to `compose.yaml` plus `compose.local.yaml` in the current
        /// working directory, or the value of `RENZU_COMPOSE_FILE`.
        #[arg(long)]
        compose_file: Option<PathBuf>,
    },
    /// Show the status of the local environment.
    Status {
        /// Target environment: `local` (Docker Compose) or `k8s`
        /// (Kubernetes via Kustomize).
        #[arg(long, default_value = "local")]
        target: String,
        /// Path to the compose file.
        ///
        /// Defaults to `compose.yaml` plus `compose.local.yaml` in the current
        /// working directory, or the value of `RENZU_COMPOSE_FILE`.
        #[arg(long)]
        compose_file: Option<PathBuf>,
    },
    /// Tear down the local environment.
    Down {
        /// Target environment: `local` (Docker Compose) or `k8s`
        /// (Kubernetes via Kustomize).
        #[arg(long, default_value = "local")]
        target: String,
        /// Path to the compose file.
        ///
        /// Defaults to `compose.yaml` plus `compose.local.yaml` in the current
        /// working directory, or the value of `RENZU_COMPOSE_FILE`.
        #[arg(long)]
        compose_file: Option<PathBuf>,
    },
    /// Manage scenarios.
    #[command(subcommand)]
    Scenario(Scenario),
    /// Run a load test against a scenario.
    LoadTest {
        /// Name of the scenario to load test.
        #[arg(long)]
        scenario: String,
        /// Test duration in seconds (1-3600).
        #[arg(long, default_value = "10")]
        duration: u64,
        /// Requests per second (mutually exclusive with --concurrency).
        #[arg(long, conflicts_with = "concurrency")]
        rate: Option<u64>,
        /// Number of concurrent clients (mutually exclusive with --rate).
        #[arg(long, conflicts_with = "rate")]
        concurrency: Option<u64>,
        /// Target URL for each request.
        #[arg(long, default_value = "http://127.0.0.1:8080/health")]
        url: String,
    },
    /// Show a report for a run.
    Report {
        /// Run identifier to report on.
        run_id: String,
    },
    /// Compare two saved experiment reports and print metric deltas.
    Compare {
        /// Identifier of the baseline run.
        left: String,
        /// Identifier of the run to compare against the baseline.
        right: String,
    },
    /// Check SLA compliance for a saved experiment run.
    Sli {
        /// Run identifier to check SLA compliance for.
        run_id: String,
        /// Availability target as a fraction in [0, 1] (default 0.99 = 99%).
        #[arg(long, default_value = "0.99")]
        availability_target: f64,
        /// Latency target for p95 in milliseconds (default 500).
        #[arg(long, default_value = "500")]
        latency_target_ms: f64,
    },
    /// Check SLO compliance and error budget for a saved experiment run.
    Slo {
        /// Run identifier to check SLO compliance for.
        run_id: String,
        /// Availability target as a fraction in [0, 1] (default 0.99 = 99%).
        #[arg(long, default_value = "0.99")]
        availability_target: f64,
        /// Latency target for p95 in milliseconds (default 500).
        #[arg(long, default_value = "500")]
        latency_target_ms: f64,
    },
    /// Correlate perf profile samples with a saved experiment run's time window.
    ProfileCorrelate {
        /// Run identifier to correlate profile samples for.
        run_id: String,
        /// Path to `perf script` output file.
        perf_script: PathBuf,
        /// Seconds between perf recording start and run start (default 0).
        #[arg(long, default_value = "0")]
        perf_offset_seconds: f64,
        /// Number of top functions to report (default 10).
        #[arg(long, default_value = "10")]
        top_n: usize,
    },
    /// Generate diagnostic hypotheses for a saved experiment run.
    Diagnose {
        /// Run identifier to diagnose.
        run_id: String,
        /// Emit machine-readable JSON output.
        #[arg(long, default_value = "false")]
        json: bool,
    },
    /// Measure resource and telemetry overhead for a load test run.
    MeasureOverhead {
        /// Name of the scenario to measure.
        scenario: String,
        /// Test duration in seconds (1-3600).
        #[arg(long, default_value = "10")]
        duration: u64,
        /// Requests per second (mutually exclusive with --concurrency).
        #[arg(long, conflicts_with = "concurrency")]
        rate: Option<u64>,
        /// Number of concurrent clients (mutually exclusive with --rate).
        #[arg(long, conflicts_with = "rate")]
        concurrency: Option<u64>,
        /// Target URL for each request.
        #[arg(long, default_value = "http://127.0.0.1:8080/health")]
        url: String,
        /// PID of the process to measure (defaults to measuring the CLI itself).
        #[arg(long)]
        pid: Option<u32>,
        /// Whether telemetry was enabled during measurement (for comparison).
        #[arg(long, default_value = "true")]
        telemetry_on: bool,
        /// Emit machine-readable JSON output.
        #[arg(long, default_value = "false")]
        json: bool,
    },
    /// Inspect and validate the resolved configuration.
    Config {
        #[command(subcommand)]
        subcommand: config::ConfigCommand,
    },
}

/// Scenario subcommands.
#[derive(Debug, Subcommand)]
enum Scenario {
    /// List available scenarios.
    List,
    /// Run a named scenario.
    Run {
        /// Name of the scenario to run.
        name: String,
        /// Target environment: `local` (Docker Compose gateway) or a custom target name.
        #[arg(long, default_value = "local")]
        target: String,
    },
}

/// Errors produced while running the `renzu` CLI.
#[derive(Debug, Error)]
pub enum CliError {
    #[error("command not yet implemented: {0}")]
    NotImplemented(String),
    #[error("CLI usage error: {0}")]
    Usage(String),
    #[error("orchestration error: {0}")]
    Orchestration(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl CliError {
    /// Exit code associated with this error.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            CliError::Usage(_) => ExitCode::from(2),
            _ => ExitCode::from(1),
        }
    }
}

/// Abstraction over environment orchestration backends.
///
/// `renzu` supports multiple target environments (`local` via Docker Compose,
/// `k8s` via Kubernetes/Kustomize). The `Orchestrator` trait lets `up`,
/// `status`, and `down` dispatch to the correct backend without free-form
/// shell string construction.
trait Orchestrator: std::fmt::Debug {
    /// Bring the environment up.
    fn up(&self) -> Result<ExitCode, CliError>;
    /// Show the status of the environment.
    fn status(&self) -> Result<ExitCode, CliError>;
    /// Tear the environment down.
    fn down(&self) -> Result<ExitCode, CliError>;
}

/// Docker Compose orchestrator for the `local` target.
#[derive(Clone, Debug)]
struct ComposeOrchestrator {
    files: Vec<PathBuf>,
}

impl ComposeOrchestrator {
    fn new(files: Vec<PathBuf>) -> Self {
        Self { files }
    }
}

impl Orchestrator for ComposeOrchestrator {
    fn up(&self) -> Result<ExitCode, CliError> {
        // Generate a git-ignored `.env` with random local credentials on first
        // `up` so compose injects secrets instead of baked-in defaults.
        ensure_env_file()?;
        let output = run_docker_compose(&self.files, &["up", "-d"])?;
        if !output.status.success() {
            return Err(CliError::Orchestration(format!(
                "docker compose up -d failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let deadline = Instant::now() + UP_TIMEOUT;
        loop {
            let ps = run_docker_compose(&self.files, &["ps"])?;
            let services = parse_compose_ps(&String::from_utf8_lossy(&ps.stdout));
            if all_ready(&services) {
                return Ok(ExitCode::from(0));
            }
            if Instant::now() >= deadline {
                return Err(CliError::Orchestration(format!(
                    "environment did not become healthy in time; not ready: {}",
                    not_ready(&services)
                )));
            }
            sleep(UP_POLL_INTERVAL);
        }
    }

    fn status(&self) -> Result<ExitCode, CliError> {
        let output = run_docker_compose(&self.files, &["ps"])?;
        if !output.status.success() {
            return Err(CliError::Orchestration(format!(
                "docker compose ps failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let services = parse_compose_ps(&String::from_utf8_lossy(&output.stdout));
        println!("{:<20} HEALTH", "SERVICE");
        for service in &services {
            println!("{:<20} {}", service.service, service.health);
        }
        if all_ready(&services) {
            Ok(ExitCode::from(0))
        } else {
            Err(CliError::Orchestration(
                "one or more services are not healthy".to_string(),
            ))
        }
    }

    fn down(&self) -> Result<ExitCode, CliError> {
        let output = run_docker_compose(&self.files, &["down"])?;
        if output.status.success() {
            Ok(ExitCode::from(0))
        } else {
            Err(CliError::Orchestration(format!(
                "docker compose down failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )))
        }
    }
}

/// Kubernetes/Kustomize orchestrator for the `k8s` target.
///
/// Invokes `kubectl` with Kustomize overlays. Commands are built as argument
/// arrays (never shell strings) to avoid injection and quoting issues.
#[derive(Clone, Debug)]
struct K8sOrchestrator {
    kustomize_dir: PathBuf,
}

impl K8sOrchestrator {
    fn new(kustomize_dir: PathBuf) -> Self {
        Self { kustomize_dir }
    }
}

impl Orchestrator for K8sOrchestrator {
    fn up(&self) -> Result<ExitCode, CliError> {
        let output = std::process::Command::new("kubectl")
            .arg("apply")
            .arg("-k")
            .arg(&self.kustomize_dir)
            .output()
            .map_err(|e| CliError::Orchestration(format!("failed to invoke kubectl: {e}")))?;
        if !output.status.success() {
            return Err(CliError::Orchestration(format!(
                "kubectl apply -k {} failed: {}",
                self.kustomize_dir.display(),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(ExitCode::from(0))
    }

    fn status(&self) -> Result<ExitCode, CliError> {
        let output = std::process::Command::new("kubectl")
            .arg("get")
            .arg("all")
            .arg("-k")
            .arg(&self.kustomize_dir)
            .output()
            .map_err(|e| CliError::Orchestration(format!("failed to invoke kubectl: {e}")))?;
        if !output.status.success() {
            return Err(CliError::Orchestration(format!(
                "kubectl get -k {} failed: {}",
                self.kustomize_dir.display(),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        print!("{stdout}");
        Ok(ExitCode::from(0))
    }

    fn down(&self) -> Result<ExitCode, CliError> {
        let output = std::process::Command::new("kubectl")
            .arg("delete")
            .arg("-k")
            .arg(&self.kustomize_dir)
            .output()
            .map_err(|e| CliError::Orchestration(format!("failed to invoke kubectl: {e}")))?;
        if !output.status.success() {
            return Err(CliError::Orchestration(format!(
                "kubectl delete -k {} failed: {}",
                self.kustomize_dir.display(),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(ExitCode::from(0))
    }
}

/// Resolve the orchestrator for a given target environment.
///
/// Returns a trait object dispatching to `ComposeOrchestrator` for `local`
/// or `K8sOrchestrator` for `k8s`.
fn orchestrator_for_target(
    target: &str,
    config: &config::Config,
) -> Result<Box<dyn Orchestrator>, CliError> {
    match target {
        "local" => {
            let files = resolve_compose_files(config.compose_file.as_deref());
            Ok(Box::new(ComposeOrchestrator::new(files)))
        }
        "k8s" => {
            let kustomize_dir = config.kustomize_dir.clone().unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .join("deploy/kustomize/overlays/k8s")
            });
            Ok(Box::new(K8sOrchestrator::new(kustomize_dir)))
        }
        other => Err(CliError::Usage(format!(
            "unknown target: {other}; expected one of {:?}",
            config::VALID_TARGETS
        ))),
    }
}

/// Compose file name used when no flag or environment variable provides one.
const COMPOSE_DEFAULT_FILE: &str = "compose.yaml";

/// Local opt-in overlay added to the default Compose file when present.
const COMPOSE_LOCAL_OVERLAY: &str = "compose.local.yaml";

/// Environment variable overriding the default compose file path.
const COMPOSE_FILE_ENV: &str = "RENZU_COMPOSE_FILE";

/// Name of the git-ignored local environment file created by `renzu up`.
const ENV_FILE_NAME: &str = ".env";

/// Interval between health polls during `renzu up`.
const UP_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Total time `renzu up` waits for all services to become ready.
const UP_TIMEOUT: Duration = Duration::from_secs(60);

/// Tokens that begin the STATUS column of `docker compose ps`.
const STATE_WORDS: &[&str] = &[
    "Up",
    "Exited",
    "Restarting",
    "Starting",
    "Paused",
    "Created",
    "Dead",
    "Exit",
];

/// Health of a single compose service as observed from `docker compose ps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    /// The service has a passing healthcheck.
    Healthy,
    /// The service is running but has no healthcheck.
    Running,
    /// The service's healthcheck is failing.
    Unhealthy,
    /// The service is not running (exited, dead, created, ...).
    Stopped,
}

impl Health {
    /// Whether the service is ready to serve traffic.
    fn is_ready(self) -> bool {
        matches!(self, Self::Healthy | Self::Running)
    }
}

impl std::fmt::Display for Health {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Healthy => write!(f, "healthy"),
            Self::Running => write!(f, "running"),
            Self::Unhealthy => write!(f, "unhealthy"),
            Self::Stopped => write!(f, "stopped"),
        }
    }
}

/// Observed state of one compose service.
#[derive(Debug, Clone)]
struct ServiceStatus {
    service: String,
    health: Health,
}

/// Run the `renzu` CLI with the given command-line arguments.
///
/// Returns an `ExitCode` suitable for passing to `std::process::exit`.
/// Help is written to stdout; usage errors are written to stderr.
pub fn run<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            return ExitCode::from(err.exit_code() as u8);
        }
    };

    // Load configuration at startup so validation errors surface immediately
    // for every command, before any handler runs.
    let config = match config::Config::load() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(2);
        }
    };

    dispatch(cli.command, &config)
}

/// Dispatch a parsed command to its handler.
fn dispatch(command: Command, config: &config::Config) -> ExitCode {
    match command {
        Command::Up {
            target,
            compose_file,
        } => {
            let config = config::Config {
                compose_file,
                ..config.clone()
            };
            match orchestrator_for_target(&target, &config) {
                Ok(orchestrator) => run_or_report(|| orchestrator.up()),
                Err(err) => {
                    eprintln!("{err}");
                    err.exit_code()
                }
            }
        }
        Command::Status {
            target,
            compose_file,
        } => {
            let config = config::Config {
                compose_file,
                ..config.clone()
            };
            match orchestrator_for_target(&target, &config) {
                Ok(orchestrator) => run_or_report(|| orchestrator.status()),
                Err(err) => {
                    eprintln!("{err}");
                    err.exit_code()
                }
            }
        }
        Command::Down {
            target,
            compose_file,
        } => {
            let config = config::Config {
                compose_file,
                ..config.clone()
            };
            match orchestrator_for_target(&target, &config) {
                Ok(orchestrator) => run_or_report(|| orchestrator.down()),
                Err(err) => {
                    eprintln!("{err}");
                    err.exit_code()
                }
            }
        }
        Command::Scenario(scenario) => match scenario {
            Scenario::List => run_or_report(scenario_list),
            Scenario::Run { name, target } => run_or_report(|| scenario_run(&name, &target)),
        },
        Command::LoadTest {
            scenario,
            duration,
            rate,
            concurrency,
            url,
        } => run_or_report(|| load_test(scenario, duration, rate, concurrency, url)),
        Command::Report { run_id } => run_or_report(move || report_command(run_id)),
        Command::Compare { left, right } => run_or_report(move || compare_command(left, right)),
        Command::Sli {
            run_id,
            availability_target,
            latency_target_ms,
        } => run_or_report(move || sli_command(&run_id, availability_target, latency_target_ms)),
        Command::Slo {
            run_id,
            availability_target,
            latency_target_ms,
        } => run_or_report(move || slo_command(&run_id, availability_target, latency_target_ms)),
        Command::ProfileCorrelate {
            run_id,
            perf_script,
            perf_offset_seconds,
            top_n,
        } => run_or_report(move || {
            profile_correlate_command(&run_id, &perf_script, perf_offset_seconds, top_n)
        }),
        Command::Diagnose { run_id, json } => {
            run_or_report(move || diagnose_command(&run_id, json))
        }
        Command::MeasureOverhead {
            scenario,
            duration,
            rate,
            concurrency,
            url,
            pid,
            telemetry_on,
            json,
        } => run_or_report(move || {
            measure_overhead_command(
                &scenario,
                duration,
                rate,
                concurrency,
                &url,
                pid,
                telemetry_on,
                json,
            )
        }),
        Command::Config { subcommand } => match subcommand {
            config::ConfigCommand::Validate => run_or_report(move || config_validate(config)),
        },
    }
}

/// Run a command handler, reporting any error on stderr, and return its exit code.
fn run_or_report(f: impl FnOnce() -> Result<ExitCode, CliError>) -> ExitCode {
    match f() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("{err}");
            err.exit_code()
        }
    }
}

/// Resolve Compose files: CLI flag > `RENZU_COMPOSE_FILE` > default files.
///
/// The default path uses `compose.yaml` with `compose.local.yaml` when that
/// opt-in overlay exists, so `renzu up` matches the documented local workflow.
fn resolve_compose_files(override_: Option<&Path>) -> Vec<PathBuf> {
    if let Some(path) = override_ {
        return vec![path.to_path_buf()];
    }
    if let Ok(path) = std::env::var(COMPOSE_FILE_ENV) {
        return vec![PathBuf::from(path)];
    }
    let base = std::env::current_dir()
        .unwrap_or_default()
        .join(COMPOSE_DEFAULT_FILE);
    let overlay = base.with_file_name(COMPOSE_LOCAL_OVERLAY);
    if overlay.exists() {
        vec![base, overlay]
    } else {
        vec![base]
    }
}

/// Invoke `docker compose -f <file>... <args...>`.
fn run_docker_compose(files: &[PathBuf], args: &[&str]) -> Result<std::process::Output, CliError> {
    let mut command = std::process::Command::new("docker");
    command.arg("compose");
    for file in files {
        command.arg("-f").arg(file);
    }
    match command.args(args).output() {
        Ok(output) => Ok(output),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(CliError::Orchestration(
            "docker compose not found: install Docker and Docker Compose".to_string(),
        )),
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to invoke docker compose: {err}"
        ))),
    }
}

/// Ensure a git-ignored `.env` with random local credentials exists.
///
/// Idempotent: an existing `.env` is never overwritten. Credentials are
/// generated with the `rand` workspace dependency, so no new crate is
/// required. The file is created with mode 0600 because it contains secrets.
fn ensure_env_file() -> Result<(), CliError> {
    let cwd = std::env::current_dir()
        .map_err(|e| CliError::Orchestration(format!("current directory: {e}")))?;
    let env_file = cwd.join(ENV_FILE_NAME);
    if env_file.exists() {
        return Ok(());
    }
    let mut rng = rand::thread_rng();
    let contents = format!(
        r#"# Renzu local credentials generated by `renzu up`.
# This file is git-ignored and must never be committed.
# Regenerate: delete `.env` and run `renzu up` again.

GF_SECURITY_ADMIN_USER={}
GF_SECURITY_ADMIN_PASSWORD={}

# Grafana credentials used by the CLI to annotate experiment windows
# (best-effort; annotations are skipped when these are unset).
RENZU_GRAFANA_USER={}
RENZU_GRAFANA_PASSWORD={}

# Bearer token for the gateway fault-control API. Compose reads this `.env`
# automatically, so the gateway and the host-side CLI must agree on the value.
RENZU_FAULT_API_TOKEN={}

# PostgreSQL credentials (inter-service only; host port publication is opt-in
# via compose.local.yaml).
RENZU_DB_USER={}
RENZU_DB_PASSWORD={}

# Non-secret configuration (overrides `.env.example` defaults when present).
RENZU_CONFIG_FILE=renzu.json
RENZU_FAULT_TTL_SECONDS=300
RENZU_TEMPO_URL=http://127.0.0.1:3200
RENZU_GRAFANA_URL=http://127.0.0.1:3000
RENZU_REPORTS_DIR=./reports
RENZU_ENVIRONMENT=local
RENZU_LOG_LEVEL=info
"#,
        random_alnum(&mut rng, 16),
        random_alnum(&mut rng, 32),
        random_alnum(&mut rng, 16),
        random_alnum(&mut rng, 32),
        random_alnum(&mut rng, 32),
        random_alnum(&mut rng, 16),
        random_alnum(&mut rng, 32),
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&env_file)
        .map_err(|e| CliError::Orchestration(format!("create {ENV_FILE_NAME}: {e}")))?;
    std::io::Write::write_all(&mut file, contents.as_bytes())
        .map_err(|e| CliError::Orchestration(format!("write {ENV_FILE_NAME}: {e}")))?;
    Ok(())
}

/// Fill `len` characters with random alphanumeric values using `rng`.
fn random_alnum(rng: &mut impl Rng, len: usize) -> String {
    std::iter::repeat_with(|| rng.sample(Alphanumeric))
        .take(len)
        .map(char::from)
        .collect()
}

/// Parse the plain-text output of `docker compose ps` into service states.
fn parse_compose_ps(output: &str) -> Vec<ServiceStatus> {
    let mut services = Vec::new();
    let mut lines = output.lines();
    lines.next(); // skip header row
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let Some(offset) = tokens
            .iter()
            .skip(2)
            .position(|token| STATE_WORDS.contains(token))
        else {
            continue;
        };
        let status_start = offset + 2;
        let service = if tokens.get(status_start.saturating_sub(1)) == Some(&"ago") {
            tokens
                .get(status_start.saturating_sub(4))
                .copied()
                .unwrap_or("?")
        } else {
            tokens
                .get(status_start.saturating_sub(2))
                .copied()
                .unwrap_or("?")
        };
        let status = tokens[status_start..].join(" ");
        let health = if status.contains("healthy") {
            Health::Healthy
        } else if status.contains("unhealthy") {
            Health::Unhealthy
        } else if status.starts_with("Up") {
            Health::Running
        } else {
            Health::Stopped
        };
        services.push(ServiceStatus {
            service: service.to_string(),
            health,
        });
    }
    services
}

/// Whether every observed service is ready.
fn all_ready(services: &[ServiceStatus]) -> bool {
    services.iter().all(|service| service.health.is_ready())
}

/// Names of services that are not ready, joined for error messages.
fn not_ready(services: &[ServiceStatus]) -> String {
    services
        .iter()
        .filter(|service| !service.health.is_ready())
        .map(|service| service.service.clone())
        .collect::<Vec<_>>()
        .join(", ")
}

/// List all available scenarios.
fn scenario_list() -> Result<ExitCode, CliError> {
    let registry = scenarios::default_registry();
    println!("Available scenarios:");
    for scenario in registry.scenarios() {
        let fault_desc = match &scenario.fault {
            scenarios::FaultType::None => "none (baseline)".to_string(),
            scenarios::FaultType::DatabaseLatency(d) => {
                format!("database latency ({}ms)", d.as_millis())
            }
            scenarios::FaultType::DownstreamTimeout(d) => {
                format!("downstream timeout ({}s)", d.as_secs())
            }
            scenarios::FaultType::ControlledError(msg) => {
                format!("controlled error: {msg}")
            }
            scenarios::FaultType::CascadingFailure => {
                "cascading failure (db latency + downstream timeout)".to_string()
            }
            scenarios::FaultType::CollectorUnavailable => {
                "telemetry collector unavailable (app responds, export broken)".to_string()
            }
            scenarios::FaultType::DatabaseConnectionFailure => {
                "database connection failure (gateway degrades)".to_string()
            }
        };
        println!(
            "  {:<20} - {} ({})",
            scenario.name, scenario.description, fault_desc
        );
    }
    Ok(ExitCode::from(0))
}

/// Run a named scenario against a target environment.
fn scenario_run(name: &str, target: &str) -> Result<ExitCode, CliError> {
    let runtime = Runtime::new().map_err(|e| CliError::Internal(format!("tokio runtime: {e}")))?;
    match runtime.block_on(scenarios::runner::run_scenario(name, target)) {
        Ok(result) => {
            if result.success {
                println!(
                    "scenario '{}' completed in {:?}",
                    result.name, result.duration
                );
                Ok(ExitCode::from(0))
            } else {
                eprintln!(
                    "scenario '{}' failed in {:?}: {}",
                    result.name,
                    result.duration,
                    result.error.unwrap_or_default()
                );
                Ok(ExitCode::from(1))
            }
        }
        Err(err) => Err(CliError::Internal(err)),
    }
}

/// Run a load test against a scenario.
///
/// Generates a unique run ID, enables the scenario's fault on the gateway,
/// generates load for the configured duration, then always disables the fault.
/// A JSON report is written to `./reports/<run-id>.json` (or
/// `$RENZU_REPORTS_DIR`) and the run ID plus results are printed to stdout.
fn load_test(
    scenario: String,
    duration_secs: u64,
    rate: Option<u64>,
    concurrency: Option<u64>,
    url: String,
) -> Result<ExitCode, CliError> {
    let workload = match (rate, concurrency) {
        (Some(rps), None) => loadgen::Workload::Rate { rps },
        (None, Some(n)) => loadgen::Workload::Concurrency { n },
        (Some(_), Some(_)) => {
            return Err(CliError::Usage(
                "--rate and --concurrency are mutually exclusive".to_string(),
            ))
        }
        (None, None) => {
            return Err(CliError::Usage(
                "either --rate or --concurrency is required".to_string(),
            ))
        }
    };

    let config = loadgen::LoadTestConfig {
        scenario: scenario.clone(),
        duration: Duration::from_secs(duration_secs),
        workload,
        url,
    };

    let mut result = match Runtime::new()
        .map_err(|e| CliError::Internal(format!("tokio runtime: {e}")))?
        .block_on(loadgen::run_load_test(&config))
    {
        Ok(result) => result,
        Err(err) => return Err(err.to_cli_error()),
    };

    let run_id = report::generate_run_id(&scenario);
    result.run_id = run_id.clone();

    let start_time = report::now_rfc3339();
    let experiment_report =
        report::build_report(&run_id, &result, result.completion_status, start_time);
    report::write_report(&experiment_report)
        .map_err(|e| CliError::Orchestration(format!("failed to write report: {e}")))?;

    println!("run id: {run_id}");
    println!("{}", result.render());
    Ok(ExitCode::from(0))
}

/// Read a saved experiment report and print it to stdout.
///
/// Unknown run IDs produce an [`CliError::Orchestration`] (exit 1); the
/// failure is never silently reported as success.
fn report_command(run_id: String) -> Result<ExitCode, CliError> {
    match report::read_report(&run_id) {
        Ok(report) => {
            let json = serde_json::to_string_pretty(&report)
                .map_err(|e| CliError::Internal(format!("serialize report: {e}")))?;
            println!("{json}");
            Ok(ExitCode::from(0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(CliError::Orchestration(format!("unknown run id: {run_id}")))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to read report {run_id}: {err}"
        ))),
    }
}

/// Compare two saved experiment reports and print a delta table to stdout.
///
/// Unknown run IDs produce an [`CliError::Orchestration`] (exit 1); the
/// failure is never silently reported as success.
fn compare_command(left: String, right: String) -> Result<ExitCode, CliError> {
    match compare::compare(&left, &right) {
        Ok(comparison) => {
            compare::print_comparison(&comparison);
            Ok(ExitCode::from(0))
        }
        Err(err) => {
            let run_id = if report::read_report(&left).is_err() {
                &left
            } else {
                &right
            };
            Err(report_read_error(run_id, err))
        }
    }
}

/// Convert a report read error into a [`CliError::Orchestration`], naming the
/// run ID that could not be read.
fn report_read_error(run_id: &str, err: std::io::Error) -> CliError {
    if err.kind() == std::io::ErrorKind::NotFound {
        CliError::Orchestration(format!("unknown run id: {run_id}"))
    } else {
        CliError::Orchestration(format!("failed to read report {run_id}: {err}"))
    }
}

/// Check SLA compliance for a saved experiment run.
///
/// Prints availability and latency SLI results against the configured
/// targets. Unknown run IDs produce an [`CliError::Orchestration`] (exit 1).
fn sli_command(
    run_id: &str,
    availability_target: f64,
    latency_target_ms: f64,
) -> Result<ExitCode, CliError> {
    match crate::sli::compute_sli_for_run(run_id, availability_target, latency_target_ms) {
        Ok(sli) => {
            println!("SLA compliance for run {}", sli.run_id);
            println!("  total requests:    {}", sli.total_requests);
            if sli.insufficient_data {
                println!("  availability:      insufficient data (no requests)");
                println!("  latency p95:       insufficient data (no requests)");
            } else {
                let avail_status = if sli.availability_met {
                    "MET"
                } else {
                    "NOT MET"
                };
                let lat_status = if sli.latency_met { "MET" } else { "NOT MET" };
                println!(
                    "  availability:      {:.2}% (target >= {:.0}%) {}",
                    sli.availability * 100.0,
                    sli.availability_target * 100.0,
                    avail_status
                );
                println!(
                    "  latency p95:       {:.1} ms (target <= {:.0} ms) {}",
                    sli.latency_p95_ms, sli.latency_target_ms, lat_status
                );
            }
            Ok(ExitCode::from(0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(CliError::Orchestration(format!("unknown run id: {run_id}")))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to read report {run_id}: {err}"
        ))),
    }
}

/// Check SLO compliance and error budget for a saved experiment run.
///
/// Prints availability and latency SLO results against the configured
/// targets, including error-budget remaining (`target − observed`).
/// Unknown run IDs produce an [`CliError::Orchestration`] (exit 1).
fn slo_command(
    run_id: &str,
    availability_target: f64,
    latency_target_ms: f64,
) -> Result<ExitCode, CliError> {
    match crate::slo::compute_slo_for_run(run_id, availability_target, latency_target_ms) {
        Ok(slo) => {
            println!("SLO compliance for run {}", slo.run_id);
            println!("  total requests:    {}", slo.total_requests);
            if slo.insufficient_data {
                println!("  availability:      insufficient data (no requests)");
                println!("  latency p95:       insufficient data (no requests)");
            } else {
                let avail_status = if slo.availability_met {
                    "MET"
                } else {
                    "NOT MET"
                };
                let lat_status = if slo.latency_met { "MET" } else { "NOT MET" };
                println!(
                    "  availability:      {:.2}% (target >= {:.0}%) {}",
                    slo.availability * 100.0,
                    slo.availability_target * 100.0,
                    avail_status
                );
                println!(
                    "  availability budget: {:+.4} ({} remaining)",
                    slo.availability_budget_remaining,
                    if slo.availability_budget_remaining > 0.0 {
                        "headroom"
                    } else {
                        "over budget"
                    }
                );
                println!(
                    "  latency p95:       {:.1} ms (target <= {:.0} ms) {}",
                    slo.latency_p95_ms, slo.latency_target_ms, lat_status
                );
                println!(
                    "  latency budget:    {:+.1} ms ({} remaining)",
                    slo.latency_budget_remaining,
                    if slo.latency_budget_remaining > 0.0 {
                        "headroom"
                    } else {
                        "over budget"
                    }
                );
            }
            Ok(ExitCode::from(0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(CliError::Orchestration(format!("unknown run id: {run_id}")))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to read report {run_id}: {err}"
        ))),
    }
}

/// Correlate perf profile samples with a saved experiment run's time window.
///
/// Prints a table of top functions observed during the run's
/// `start_time` + `duration_secs` window.
/// Unknown run IDs produce an [`CliError::Orchestration`] (exit 1).
fn profile_correlate_command(
    run_id: &str,
    perf_script_path: &PathBuf,
    offset_seconds: f64,
    top_n: usize,
) -> Result<ExitCode, CliError> {
    match crate::profile::correlate_profile_for_run(run_id, perf_script_path, offset_seconds, top_n)
    {
        Ok(result) => {
            println!(
                "Profile correlation for run {} ({}s)",
                result.run_id, result.duration_secs
            );
            println!("  samples in window: {}", result.samples_in_window);
            if result.top_functions.is_empty() {
                println!("  top functions:     none observed in window");
            } else {
                println!("  top functions:");
                for (function, count) in &result.top_functions {
                    println!("    {:<40} {}", function, count);
                }
            }
            Ok(ExitCode::from(0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(CliError::Orchestration(format!("unknown run id: {run_id}")))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to correlate profile {run_id}: {err}"
        ))),
    }
}

/// Generate diagnostic hypotheses for a saved experiment run.
///
/// Prints a human-readable table of hypotheses (each with kind, confidence,
/// evidence, and uncertainty) or JSON with `--json`.
/// Unknown run IDs produce an [`CliError::Orchestration`] (exit 1).
fn diagnose_command(run_id: &str, json: bool) -> Result<ExitCode, CliError> {
    match crate::diagnose::diagnose_for_run(run_id) {
        Ok(result) => {
            if json {
                let json_str = serde_json::to_string_pretty(&result)
                    .map_err(|e| CliError::Internal(format!("serialize diagnosis: {e}")))?;
                println!("{json_str}");
            } else {
                println!(
                    "Diagnosis for run {} (scenario: {})",
                    result.run_id, result.scenario
                );
                if result.insufficient_data {
                    println!("  insufficient data: no requests recorded");
                } else {
                    println!("  hypotheses:");
                    for hypothesis in &result.hypotheses {
                        let kind_str = match hypothesis.kind {
                            crate::diagnose::HypothesisKind::Observation => "observation",
                            crate::diagnose::HypothesisKind::Inference => "inference",
                        };
                        println!(
                            "  - [{}] {} (confidence: {}, kind: {})",
                            hypothesis.id, hypothesis.text, hypothesis.confidence, kind_str
                        );
                        if !hypothesis.evidence.is_empty() {
                            println!("      evidence:");
                            for evidence in &hypothesis.evidence {
                                println!("        * {evidence}");
                            }
                        }
                        if let Some(uncertainty) = &hypothesis.uncertainty {
                            println!("      uncertainty: {uncertainty}");
                        }
                    }
                }
            }
            Ok(ExitCode::from(0))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(CliError::Orchestration(format!("unknown run id: {run_id}")))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to diagnose run {run_id}: {err}"
        ))),
    }
}

/// Measure resource and telemetry overhead for a load test run.
///
/// Prints a human-readable table of CPU/memory deltas and throughput/error
/// rate, or JSON with `--json`.
#[allow(clippy::too_many_arguments)]
fn measure_overhead_command(
    scenario: &str,
    duration: u64,
    rate: Option<u64>,
    concurrency: Option<u64>,
    url: &str,
    pid: Option<u32>,
    telemetry_on: bool,
    json: bool,
) -> Result<ExitCode, CliError> {
    match crate::overhead::measure_overhead(
        scenario,
        duration,
        rate,
        concurrency,
        url,
        pid,
        telemetry_on,
    ) {
        Ok(result) => {
            if json {
                let json_str = serde_json::to_string_pretty(&result)
                    .map_err(|e| CliError::Internal(format!("serialize overhead: {e}")))?;
                println!("{json_str}");
            } else {
                println!(
                    "Overhead measurement for scenario {} ({}s)",
                    result.scenario, result.duration_secs
                );
                println!("  target:            {}", result.url);
                if let Some(pid) = result.measured_pid {
                    println!("  measured pid:      {}", pid);
                }
                println!("  telemetry on:      {}", result.telemetry_on);
                if let Some(rps) = result.rate_rps {
                    println!("  rate:              {} rps", rps);
                }
                if let Some(n) = result.concurrency {
                    println!("  concurrency:       {}", n);
                }
                println!(
                    "  CPU user delta:    {:.3} s",
                    result.cpu_user_delta_seconds
                );
                println!(
                    "  CPU system delta:  {:.3} s",
                    result.cpu_system_delta_seconds
                );
                println!("  VmRSS delta:       {} kB", result.vm_rss_delta_kb);
                println!(
                    "  requests:          {} total, {} successful, {} failed",
                    result.total_requests, result.successful, result.failed
                );
                println!("  throughput:        {:.1} rps", result.throughput_rps);
                println!("  error rate:        {:.1}%", result.error_rate_percent);
            }
            Ok(ExitCode::from(0))
        }
        Err(err) => Err(CliError::Orchestration(format!(
            "failed to measure overhead: {err}"
        ))),
    }
}

/// Validate the resolved configuration and print a secret-redacted summary.
///
/// Validation errors are [`CliError::Usage`] (exit 2) so invalid configuration
/// is clearly distinguished from orchestration failures (exit 1).
fn config_validate(config: &config::Config) -> Result<ExitCode, CliError> {
    config
        .validate()
        .map_err(|e| CliError::Usage(e.to_string()))?;
    println!("config OK");
    println!("{config}");
    Ok(ExitCode::from(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    static ENV_FILE_LOCK: Mutex<()> = Mutex::new(());
    static NEXT_ENV_TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn ensure_env_file_creates_env_when_absent() {
        let _guard = ENV_FILE_LOCK.lock().unwrap();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        assert!(!dir.join(ENV_FILE_NAME).exists());
        ensure_env_file().expect("env generation should succeed");
        let env_file = dir.join(ENV_FILE_NAME);
        assert!(env_file.exists());
        let contents = fs::read_to_string(&env_file).expect("read .env");
        assert!(contents.contains("GF_SECURITY_ADMIN_USER="));
        assert!(contents.contains("RENZU_FAULT_API_TOKEN="));
        assert!(contents.contains("RENZU_DB_PASSWORD="));
        assert!(
            !contents.contains("admin"),
            "no default credentials: {contents}"
        );
        assert!(
            !contents.contains("local-fault-token"),
            "no default token: {contents}"
        );
        let _ = std::env::set_current_dir(&prev);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_env_file_is_idempotent() {
        let _guard = ENV_FILE_LOCK.lock().unwrap();
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        fs::write(dir.join(ENV_FILE_NAME), "sentinel-content\n").expect("write sentinel");
        ensure_env_file().expect("idempotent call should succeed");
        let contents = fs::read_to_string(dir.join(ENV_FILE_NAME)).expect("read .env");
        assert_eq!(
            contents, "sentinel-content\n",
            "existing .env must not be overwritten"
        );
        let _ = std::env::set_current_dir(&prev);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn ensure_env_file_is_mode_0600() {
        let _guard = ENV_FILE_LOCK.lock().unwrap();
        use std::os::unix::fs::PermissionsExt;
        let dir = unique_temp_dir();
        let prev = std::env::current_dir().unwrap();
        let _ = std::env::set_current_dir(&dir);
        ensure_env_file().expect("env generation should succeed");
        let mode = fs::metadata(dir.join(ENV_FILE_NAME))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, ".env must be mode 0600");
        let _ = std::env::set_current_dir(&prev);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn orchestrator_for_target_accepts_local() {
        let config = config::Config {
            target: "local".to_string(),
            ..base_test_config()
        };
        let result = orchestrator_for_target("local", &config);
        assert!(
            result.is_ok(),
            "local target should succeed: {:?}",
            result.err()
        );
    }

    #[test]
    fn orchestrator_for_target_accepts_k8s() {
        let config = config::Config {
            target: "k8s".to_string(),
            kustomize_dir: Some(std::env::temp_dir().join("renzu-test-kustomize")),
            ..base_test_config()
        };
        let result = orchestrator_for_target("k8s", &config);
        assert!(
            result.is_ok(),
            "k8s target should succeed: {:?}",
            result.err()
        );
    }

    #[test]
    fn orchestrator_for_target_rejects_invalid_target() {
        let config = base_test_config();
        let result = orchestrator_for_target("production", &config);
        assert!(
            result.is_err(),
            "invalid target should fail: {:?}",
            result.ok()
        );
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("unknown target"),
            "error should mention unknown target: {err}"
        );
    }

    #[test]
    fn orchestrator_for_target_uses_config_kustomize_dir() {
        let custom = std::env::temp_dir().join("renzu-test-custom-kustomize");
        let config = config::Config {
            target: "k8s".to_string(),
            kustomize_dir: Some(custom.clone()),
            ..base_test_config()
        };
        let orchestrator =
            orchestrator_for_target("k8s", &config).expect("k8s target should succeed");
        // Call status which constructs kubectl args; verify it doesn't panic
        // and returns an error (kubectl not available in test env).
        let result = orchestrator.status();
        assert!(
            result.is_err(),
            "kubectl status should error in test env: {:?}",
            result.ok()
        );
    }

    fn base_test_config() -> config::Config {
        config::Config {
            compose_file: None,
            fault_api_token: None,
            fault_ttl_seconds: Some(300),
            target: "local".to_string(),
            kustomize_dir: None,
            registry: "ghcr.io/mavomen".to_string(),
            tempo_url: "http://127.0.0.1:3200".to_string(),
            grafana_url: "http://127.0.0.1:3000".to_string(),
            grafana_user: None,
            grafana_password: None,
            reports_dir: "./reports".to_string(),
            environment: "local".to_string(),
            log_level: "info".to_string(),
        }
    }

    fn unique_temp_dir() -> PathBuf {
        let n = NEXT_ENV_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("renzu-env-test-{n}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }
}
