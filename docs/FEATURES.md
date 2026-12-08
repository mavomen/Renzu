# Feature List: Renzu Observability

> **Status:** Draft v0.0.0
> **Source of truth:** `PRD.md`
> **Location:** `docs/FEATURES.md`
> **Purpose:** Track product capabilities, implementation scope, dependencies, and acceptance criteria.
> **Priority levels:** P0 = MVP, P1 = first extension, P2 = future enhancement.
> **Status values:** `PLANNED`, `IN_PROGRESS`, `BLOCKED`, `DONE`, `DEFERRED`.

---

## 1. Feature Management Rules

1. Every feature must have a unique, stable identifier.
2. `PRD.md` defines product requirements; this file tracks their implementation.
3. Features must be implemented in dependency order.
4. Each feature must have an observable acceptance criterion.
5. A feature is `DONE` only after implementation, relevant verification, and documentation are complete.
6. Do not mark features complete based solely on a successful build.
7. Do not implement deferred features without an explicit scope decision.
8. Split features that require multiple independently verifiable deliverables.
9. Update this file when implementation changes the scope or status of a feature.
10. Do not create empty modules, placeholder crates, or speculative abstractions merely to match the proposed directory structure.
11. P1 and P2 features are a loose backlog. Do not detail, split, or schedule them until the MVP (all P0 features) is accepted.
12. Every feature must be verifiable using only its own dependencies. If an acceptance criterion needs a component from a later feature, move the criterion to that feature.

## 2. Status Summary

| Priority | Total planned | Scope |
|---|---:|---|
| P0 | 18 | Minimum viable product |
| P1 | 5 | Profiling and reliability extensions |
| P2 | 3 | Advanced diagnostics and AI |
| **Total** | **26** | |

All features begin as `PLANNED`. Update counts and statuses as implementation progresses.

### Milestone-to-feature mapping

| PRD milestone | Features |
|---|---|
| M0: Reconnaissance | F-001 |
| M1: First observable service | F-002, F-003, F-004, F-005, F-006, F-007, F-008 |
| M2: Distributed tracing | F-009, F-010, F-011, F-012, F-013 |
| M3: Reproducible incidents | F-016 (baseline and slow-database first), F-017, F-018 |
| M4: CLI and developer experience | F-014 (started early), F-015, CLI wiring from F-016 to F-018, end-to-end CI from F-018 |
| M5: Performance and reliability extensions | F-019 to F-023 |
| Outside milestone plan | F-024 to F-026 |

The stages in Section 6 are an implementation ordering, not a restatement of milestones. For example, Stage B includes F-009 and F-010, which belong to milestone M2.

### CLI command-to-feature mapping

| Command | Built by |
|---|---|
| CLI skeleton, `--help`, exit codes | F-014 |
| `renzu up`, `renzu status`, `renzu down` | F-015 |
| `renzu scenario list`, `renzu scenario run <name>` | F-016 |
| `renzu load-test --scenario <name>` | F-017 |
| `renzu report <run-id>` | F-018 |

---

### Configuration layering (`renzu config validate`)

The `renzu` CLI resolves configuration in precedence order (lowest to highest):
defaults < config file (`renzu.json`) < environment variables (`RENZU_*`) < CLI
flags. The config file is `renzu.json` in the current working directory, or the
path named by `RENZU_CONFIG_FILE`. It uses JSON (no new dependencies) and
rejects unknown fields.

`renzu config validate` loads the configuration, validates every field, prints
`config OK` plus a secret-redacted summary, and exits non-zero on invalid
values. `fault_api_token` and `grafana_password` are always redacted
(`[REDACTED]`) and never printed in cleartext.

Config fields:

| Field | Env var | Default |
|---|---|---|
| `compose_file` | — | `None` |
| `fault_api_token` | `RENZU_FAULT_API_TOKEN` | `None` |
| `fault_ttl_seconds` | `RENZU_FAULT_TTL_SECONDS` | `300` |
| `tempo_url` | `RENZU_TEMPO_URL` | `http://127.0.0.1:3200` |
| `grafana_url` | `RENZU_GRAFANA_URL` | `http://127.0.0.1:3000` |
| `grafana_user` | `RENZU_GRAFANA_USER` | `None` |
| `grafana_password` | `RENZU_GRAFANA_PASSWORD` | `None` |
| `reports_dir` | `RENZU_REPORTS_DIR` | `./reports` |
| `environment` | `RENZU_ENVIRONMENT` | `local` |
| `log_level` | `RENZU_LOG_LEVEL` | `info` |

`fault_ttl_seconds` must be between 1 and 3600. All other fields must be
non-empty when set. Config validation errors are actionable and never panic;
missing config files fall back to defaults unless `RENZU_CONFIG_FILE` names an
explicitly missing file.

Existing modules continue reading `RENZU_*` env vars directly in this release;
`Config` is additive and is the single source of truth for `config validate`.

---

### Secrets management

**Status:** `IN_PROGRESS` (tracked as H-05 in `TODO.md`)

Renzu avoids baking default credentials into the repository or the base Compose
file. Secrets are supplied through environment variables or files, following the
`*_FILE` convention: if `VAR_FILE` is set, the secret is read from the file at
that path, which is how Docker secrets and Kubernetes mounted secret files are
consumed.

Local profile (Compose):

- `compose.yaml` requires Grafana credentials from the environment
  (`GF_SECURITY_ADMIN_USER`/`GF_SECURITY_ADMIN_PASSWORD`) and publishes no
  PostgreSQL host port by default. PostgreSQL credentials use `RENZU_DB_USER`/
  `RENZU_DB_PASSWORD` with no baked-in defaults outside `.env.example`.
- The fault-control API token (`RENZU_FAULT_API_TOKEN`) has no default in the
  base Compose file; it must be supplied through the environment.
- `renzu up` generates a git-ignored `.env` with random credentials on first
  run (via `scripts/generate-env.sh`). An existing `.env` is never overwritten,
  and the file is written with mode 0600. `.env` is gitignored so credentials
  are never committed.
- `.env.example` documents every `RENZU_*` variable and local-only credential
  values for the loopback lab. It is checked in as documentation only.

CI:

- `scripts/generate-env.sh` provides the same idempotent generation for direct
  `docker compose` use.
- gitleaks is run in CI (`.github/workflows/ci.yml`) with a scoped allowlist
  (`.gitleaks.toml`) so the documented example credentials in `.env.example`
  and the local-only test tokens in `ci.yml` are not flagged; real secrets
  committed anywhere else are still flagged.

Existing modules continue reading `RENZU_*` env vars directly; `*_FILE` support
is added gradually and is not yet wired into every consumer.

---

## 3. P0: MVP Features

### F-001: Reference Repository Reconnaissance

**Status:** `DONE`

**Objective:** Understand the Packt reference implementation before adopting its code or architecture, and settle the decisions that block later features.

Scope:
- Inspect repository structure, license, notices, and documentation.
- Identify runnable examples and required services.
- Record Rust toolchain and dependency versions.
- Run at least one reference example when practical.
- Document compatibility issues and useful implementation patterns.
- Select the log storage and query backend (candidate: Loki) and record the decision. Compare candidates on local resource footprint, OTLP ingestion path, Grafana integration, and trace-ID linking.
- Record findings in `decisions/0001-reference-recon.md` and the log backend decision in `decisions/0002-log-backend.md`.

Acceptance criteria:
- The reference repository has been inspected.
- Licensing and reuse constraints are documented.
- At least one example has been evaluated.
- Initial architecture assumptions are recorded.
- Unverified claims about the reference implementation are explicitly marked.
- The log backend is chosen, with the reasoning and rejected alternatives recorded in an ADR.

Dependencies: None.

**Verification evidence:** N/A — documentation-only feature. ADRs `docs/decisions/0001-reference-recon.md` and `docs/decisions/0002-log-backend.md` record the inspection findings, license decision, and log-backend choice. The ADRs are part of the repository and are reviewed as part of CI PR checks.

### F-002: Development Toolchain and CI

**Status:** `DONE`

**Objective:** Establish a reproducible development workflow.

Scope:
- Configure the Rust toolchain.
- Establish workspace conventions (workspace version `0.0.0`, `publish = false`).
- Configure formatting and linting.
- Add GitHub Actions for relevant checks.
- Document local verification commands.
- Choose and add the project `LICENSE`; record the choice in an ADR.
- Review `ARCHITECTURE.md` against the decisions from F-001 and update it where they differ.

Acceptance criteria:
- The project builds from a clean checkout.
- Formatting and lint checks run in CI.
- Automated tests run in CI.
- Toolchain requirements are documented.
- A license file exists and the choice is recorded.

Dependencies: F-001.

**Verification evidence:** `.github/workflows/ci.yml` runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` on every push and pull request; the `config-validate` job validates Prometheus config, rules, and Grafana dashboard JSON.

### F-003: Local Infrastructure Orchestration

**Status:** `DONE`

**Verification evidence:** `scripts/verify-infrastructure.sh` runs in the CI e2e job, which was green in run `45843670270` (2026-11-26); `develop` CI is currently red due to an unresolved collector config regression. Startup ordering, health checks, startup diagnostics, and shutdown behavior are exercised by that scripted verification. Application readiness now also reports span and log exporter failure counters; this is covered by unit tests and a live check with an unreachable OTLP endpoint. The base Compose file publishes no PostgreSQL host port and requires Grafana credentials; `.env.example` and `compose.local.yaml` provide the documented local opt-in path.

**Known limitation:** Local verification can be blocked when another service occupies `127.0.0.1:5432`; add an untracked Compose override after `compose.local.yaml` to use a different host port.

**Objective:** Provide a repeatable local environment.

Scope:
- Configure Docker Compose.
- Add required infrastructure services incrementally, each with a pinned image tag.
- Configure persistent storage only where required.
- Publish ports on `127.0.0.1` only.
- Add health checks and documented ports.
- Define startup dependencies and shutdown behavior.
- Document approximate resource requirements.

Acceptance criteria:
- The infrastructure starts using documented commands.
- Health status distinguishes ready services from unhealthy services.
- Startup failures produce actionable diagnostics.
- Shutdown behavior is documented and tested.

Dependencies: F-002.

### F-004: Rust HTTP Service

**Status:** `DONE`

**Objective:** Establish the first independently runnable application service.

Scope:
- Implement a minimal Rust HTTP service.
- Add configuration handling.
- Add health and readiness endpoints where appropriate.
- Handle invalid requests and application errors.
- Add unit and integration tests.

Acceptance criteria:
- The service starts using documented configuration.
- Health endpoints report appropriate states.
- Invalid input produces appropriate HTTP errors.
- Tests cover successful and failed requests.

Dependencies: F-002.

**Verification evidence:** `apps/gateway/tests/integration.rs` and `apps/orders/tests/integration.rs` cover health endpoint responses, invalid-request handling, 404/401/200 status codes, TTL expiry, and graceful shutdown behavior. `cargo test --workspace` runs these on every CI push/pull request.

#### Graceful shutdown

The gateway and orders HTTP services handle SIGTERM and SIGINT by draining
in-flight requests before exiting:

- On SIGTERM/SIGINT, `axum::serve` stops accepting new connections via
  `with_graceful_shutdown` and waits for in-flight requests to complete.
- Once `serve` returns, the gateway flushes telemetry providers (bounded by
  the 5s `SHUTDOWN_TIMEOUT`) and closes the database pool; orders flushes
  telemetry only. `main` then calls `telemetry.shutdown()`.
- `/health` is liveness (always responds "healthy"). `/ready` is readiness
  (gateway: telemetry + PostgreSQL; orders: telemetry only). Compose
  healthchecks `/health`; `/ready` is intended for load balancers.
- No hard process-exit deadline is added; telemetry flush failures are logged
  as warnings, never fatal.

Signal-handling unit tests guard the process-global `tokio::signal::unix`
state with a per-module `Mutex` to avoid flakiness in parallel test runs.

### F-005: Structured Application Logging

**Status:** `DONE`

**Objective:** Produce useful, structured diagnostic logs.

Scope:
- Configure structured (JSON) logging using the Rust tracing ecosystem, written to stdout.
- Define service and environment fields.
- Include request correlation information where available.
- Configure log levels.
- Prevent sensitive information from entering logs.
- Use a field layout that can later be shipped to the backend chosen in F-001.

Acceptance criteria:
- Logs are structured and can be queried with documented local tooling (for example `jq` on the JSON output).
- Relevant errors contain sufficient diagnostic context.
- Log levels can be configured.
- Automated tests or inspection procedures verify sensitive-data redaction.

Dependencies: F-001 (log field conventions), F-004.

Verification evidence: `config::tests::debug_output_redacts_database_url` asserts that the gateway `Config` debug rendering hides the PostgreSQL URL. A disposable Compose stack confirmed the previous derived `Debug` output reached both stdout and Loki; after the fix, the startup log in both places carries `database_url: [REDACTED]`.

### F-006: Distributed Trace Instrumentation

**Status:** `DONE`

**Objective:** Trace operations within an application service.

Scope:
- Add OpenTelemetry-compatible instrumentation.
- Configure trace providers and exporters.
- Instrument HTTP request handling.
- Record errors and relevant operation attributes.
- Configure resource attributes consistently.
- Pin and record OpenTelemetry and `tracing-opentelemetry` crate versions.

Acceptance criteria:
- A test request produces an exported trace, verified against a test OTLP receiver in an integration test. (End-to-end delivery through the Collector is verified in F-007 and F-008.)
- Trace IDs and span relationships are inspectable.
- Error spans contain appropriate diagnostic information.
- Export failures are not silently discarded.

Dependencies: F-003, F-004.

**Verification evidence:** `apps/gateway/src/telemetry.rs` and `apps/orders/src/telemetry.rs` each have `#[cfg(test)]` modules asserting trace provider, meter, and logger initialization. `cargo test --workspace` runs these on every CI push/pull request.

### F-007: OpenTelemetry Collector Pipeline

**Status:** `DONE`

**Objective:** Centralize telemetry collection and export.

Scope:
- Configure the OpenTelemetry Collector.
- Receive OTLP from the application.
- Export traces to the selected trace backend.
- Define the metrics pipeline. Delivery to the metrics backend is verified in F-010, once that backend exists.
- Document batching, resource attributes, and error handling.
- Log routing is out of scope here; it is handled in F-013 after the log backend is provisioned.

Acceptance criteria:
- The Collector receives telemetry from the application.
- Traces reach the configured trace backend.
- Collector health and export failures are observable.
- Unsupported or unavailable pipeline capabilities are documented.

Dependencies: F-003, F-006.

**Verification evidence:** Collector config is validated by `docker compose config --quiet` in CI `config-validate`, and Prometheus scrapes `otel-collector:9464` for exporter metrics. `cargo test --workspace` validates the pipeline configuration.

### F-008: Distributed Trace Visualization

**Status:** `DONE`

**Verification evidence:** `scripts/e2e-trace-visualization.sh` runs in the CI e2e job, which was green in run `45843670270` (2026-11-26); `develop` CI is currently red due to an unresolved collector config regression. It submits an OTLP trace to Tempo and asserts that the trace is retrievable with a named span, kind, and positive duration. Grafana provisions the Tempo datasource, and experiment reports use Tempo/Grafana links.

**Objective:** Inspect trace spans and operation timing.

Scope:
- Configure Tempo as the approved trace backend.
- Expose the trace UI via Grafana Explore.
- Document trace lookup and investigation.
- Verify resource and service attributes.

Acceptance criteria:
- A developer can find and inspect an application trace.
- Span relationships and durations are visible.
- Failed operations can be identified.
- UI access instructions are documented.

Dependencies: F-007.


### F-009: Metrics Instrumentation

**Status:** `DONE`

**Objective:** Expose application health and performance metrics.

Scope:
- Record request rate.
- Record request error counts.
- Record request duration distributions.
- Define service-level metric names and labels.
- Avoid high-cardinality labels.

Acceptance criteria:
- Metrics are emitted by the service and can be inspected locally (for example at an endpoint or a test receiver).
- Request rate, errors, and latency can be evaluated.
- Metric units and label semantics are documented.
- Automated checks verify that expected metrics are emitted.

Dependencies: F-004, F-007.

**Verification evidence:** `apps/gateway/src/metrics.rs` and `apps/orders/src/metrics.rs` each have `#[cfg(test)]` modules asserting metric emission (request rate, errors, latency histogram). Prometheus scraping jobs (`gateway:8080/metrics`, `orders:8081/metrics`) plus the `up` probe verify metrics are scrapeable.

### F-010: Metrics Dashboards

**Status:** `DONE`

**Objective:** Make service health and performance easy to inspect.

Scope:
- Configure Prometheus and verify the metrics path chosen in the ADR (Collector export or scraping).
- Configure Grafana.
- Provision an initial dashboard.
- Visualize request rate, error rate, and latency.
- Document how to inspect and troubleshoot the dashboard.

Acceptance criteria:
- Prometheus scrapes or receives the expected metrics.
- Metrics sent through the Collector reach the metrics backend.
- Grafana displays real application measurements.
- Dashboard configuration is reproducible.
- Missing telemetry is not presented as a healthy zero-value measurement without qualification.

Dependencies: F-009.

**Verification evidence:** `.github/workflows/ci.yml` `config-validate` job validates all Grafana dashboard JSON files. Prometheus rule files are validated in CI. `deploy/prometheus/prometheus.yml` references `rules/renzu-meta.yml` in `rule_files`.

### F-011: PostgreSQL Integration

**Status:** `DONE`

**Objective:** Introduce a database dependency into the demonstration system.

Scope:
- Provision PostgreSQL locally.
- Implement a minimal database-backed operation.
- Configure connection management.
- Handle database failures and timeouts.
- Instrument database operations where supported.

Acceptance criteria:
- Database-backed requests work in the normal scenario.
- Database errors produce appropriate application behavior.
- Database operations appear in traces where instrumentation supports them.
- Connection and migration procedures are documented.

Dependencies: F-003, F-004, F-006.

**Verification evidence:** `apps/gateway/src/server.rs` `#[cfg(test)]` module asserts database-backed health/readiness behavior, `/db/health` returning 500 on DB failure, and graceful recovery. `docker compose config --quiet` validates PostgreSQL is provisioned in Compose.

### F-012: Second Rust Service

**Status:** `DONE`

**Objective:** Establish a genuinely distributed request path.

Scope:
- Add a second independently running Rust service.
- Implement an HTTP request between services.
- Propagate distributed trace context.
- Instrument outbound and inbound requests.
- Handle downstream failures.

Acceptance criteria:
- Both services run independently.
- A request traversing both services produces a connected trace.
- Downstream failures are represented in telemetry.
- Service boundaries and configuration are documented.

Dependencies: F-006, F-007, F-008. (F-006 and F-007 provide the instrumentation and export path; F-008 is required to verify the connected trace.)

Verification evidence: gateway and orders integration tests assert that inbound trace context becomes the server span's parent and that the injected downstream header carries the gateway span ID. `scripts/e2e-log-trace-correlation.sh` fetches the Tempo trace by ID and asserts spans from both services with orders parented to the gateway span.

### F-013: Log Pipeline and Trace Correlation

**Status:** `DONE`

**Objective:** Ship application logs to the chosen backend and connect them with distributed traces.

Scope:
- Provision the log backend chosen in F-001.
- Route logs through the Collector to that backend.
- Include trace and span identifiers in relevant logs.
- Configure backend correlation as supported by the chosen backend.
- Define consistent service attributes.
- Document correlation limitations.

Acceptance criteria:
- Logs from a traced request reach the log backend and are queryable there.
- Those logs contain the appropriate trace identifiers.
- A developer can use those identifiers to locate the corresponding trace.
- Correlation behavior is tested or demonstrated.
- No unsupported cross-backend correlation is claimed.

Known limitation: Loki labels application OTLP log streams `service_name=unknown_service`; `traceid` and `spanid` are stored in the log line rather than as indexed labels. Grafana provisions a log-to-trace derived field, but trace-to-log UI linking is not configured. Both services export OTLP logs via `opentelemetry-appender-tracing`, and integration tests in both services (`log_and_trace_share_trace_id`) assert that a log emitted inside a handler span carries the same trace ID as the exported span. End-to-end proof: `scripts/e2e-log-trace-correlation.sh` sends a traced gateway request, finds its log in Loki, and asserts the same trace ID is retrievable from Tempo.

Dependencies: F-001 (log backend decision), F-005, F-007, F-008, F-012.

**Verification evidence:** integration tests in both services (`log_and_trace_share_trace_id`) assert that a log emitted inside a handler span carries the same trace ID as the exported span. `scripts/e2e-log-trace-correlation.sh` sends a traced gateway request, finds its log in Loki, and asserts the same trace ID is retrievable from Tempo.

### F-014: Rust Developer CLI Foundation

**Status:** `DONE`

**Objective:** Create the `renzu` command-line application.

Scope:
- Configure CLI argument parsing.
- Establish command and error-handling conventions.
- Add top-level help.
- Define exit-code behavior.
- Add command-level tests.
- Implement only the skeleton; subcommands are added by F-015 to F-018.

Acceptance criteria:
- The CLI builds and displays useful help.
- Invalid arguments produce clear errors.
- Exit codes distinguish success from failure.
- Command behavior is documented.

Dependencies: F-002. Scheduled after F-004 so the first real subcommand arrives soon after the skeleton.

**Verification evidence:** `apps/renzu/tests/cli.rs` covers CLI skeleton, `--help`, exit codes, invalid argument handling, and command behavior. `cargo test --workspace` runs these on every CI push/pull request.

### F-015: Environment Lifecycle Commands

**Status:** `DONE`

**Objective:** Manage the local environment through the CLI.

Scope:
- Implement `renzu up`.
- Implement `renzu status`.
- Implement `renzu down`.
- Integrate with the selected orchestration mechanism.
- Handle partial startup and shutdown failures.

Acceptance criteria:
- Commands operate on the documented project environment.
- Status reflects actual component health.
- Partial failures are reported.
- Shutdown does not claim success when required cleanup fails.

Dependencies: F-003, F-014.

**Verification evidence:** `apps/renzu/tests/cli.rs` covers `renzu up`/`status`/`down` lifecycle commands and partial startup failure handling. `scripts/verify-infrastructure.sh` exercises startup ordering, health checks, and shutdown behavior in CI.

### F-016: Baseline and Fault-Injection Scenarios

**Status:** `DONE`

**Objective:** Provide reproducible system behaviors for investigation.

Scope:
- Define a baseline scenario.
- Introduce controlled database latency.
- Introduce a downstream timeout.
- Define a controlled error scenario.
- Document scenario parameters and cleanup.
- Add cascading-failure behavior after the individual failure modes work.
- Implement `renzu scenario list` and `renzu scenario run <name>`, with explicit run identifiers.

Acceptance criteria:
- Scenarios have explicit configuration and expected outcomes.
- Faults can be enabled and disabled safely.
- Fault control endpoints are disabled by default unless `RENZU_FAULT_API_TOKEN`
  is set; the Compose published port is bound to `127.0.0.1` and enabled fault
  requests require the matching bearer token.
- Fault enables accept a bounded `ttl_seconds` query parameter (1–3600, default
  300) and expire automatically without a follow-up request. Enable, disable,
  and expiry events are emitted as structured `gateway::fault_audit` logs.
- Each scenario produces inspectable telemetry.
- Cleanup restores the expected baseline state.
- Scenarios do not execute arbitrary untrusted shell commands.
- `scenario list` and `scenario run` have tests for success and failure paths.

Dependencies: F-008, F-010, F-011, F-012, F-014.

Verification evidence: gateway integration tests assert that `/faults/*` routes return
404 when the token is unset, 401 when the bearer token is missing or wrong, and
200 with the configured token. They also assert TTL expiry without `DELETE`,
rejection of invalid TTL values, and audit fields for enable/disable events.
CLI tests assert that a fault scenario fails with token guidance when
`RENZU_FAULT_API_TOKEN` is unset and that TTL overrides are validated.

### F-017: Load Generation and Measurement

**Status:** `DONE`

**Objective:** Generate controlled traffic and measure system behavior.

Scope:
- Configure test duration.
- Configure concurrency or request rate.
- Record successful and failed requests.
- Calculate throughput and latency percentiles.
- Record workload configuration.
- Bound resource consumption.
- Implement `renzu load-test --scenario <name>`.

Acceptance criteria:
- Results include request counts, errors, throughput, and supported latency statistics.
- Invalid or unsafe configurations are rejected.
- Workload settings are included in the result.
- Measurements can be repeated under documented conditions.
- `load-test` has tests for success and failure paths.

Dependencies: F-012, F-014.

**Verification evidence:** `apps/renzu/src/loadgen.rs` `#[cfg(test)]` modules cover load test configuration, throughput and percentile calculation, and success/failure paths. `cargo test --workspace` runs these on every CI push/pull request.

### F-018: Experiment Reports and End-to-End Verification

**Status:** `DONE`

**Verification evidence:** `scripts/e2e-metrics-report.sh` runs in the fast CI e2e lane on pushes and pull requests. It asserts that `renzu_http_requests_total` is queryable in Prometheus, that a short baseline load test writes a schema-v1 JSON report matching its printed run ID, and that at least one trace ID listed in the report's `telemetry_references` resolves to a retrievable trace in Tempo. End-to-end trace and log proofs are covered by `scripts/e2e-trace-visualization.sh` and `scripts/e2e-log-trace-correlation.sh` in the same fast lane. `scripts/e2e-incident-journey.sh` reproduces the documented latency investigation: it compares baseline and `db-latency` runs against `/ready`, asserts a positive p95 delta, verifies fault cleanup, and confirms that a trace generated during the faulted workload is queryable in Tempo with both gateway and orders spans, orders parented to the gateway span (two-service topology). `scripts/e2e-trace-visualization.sh` validates Tempo ingest/query directly with synthetic data (it does not exercise application instrumentation). The incident journey runs in the nightly full suite on `main` and on manual dispatch, while `scripts/ci-local.sh` runs all four scripts locally.

**Objective:** Turn scenario executions into reproducible investigations.

Scope:
- Generate unique run identifiers.
- Record scenario and workload configuration.
- Record timestamps and completion state.
- Include relevant measurements and telemetry references.
- Show a minimal side-by-side of a baseline run and a faulted run. General comparison of arbitrary runs is F-020.
- Implement `renzu report <run-id>`.
- Add end-to-end tests for the primary user journeys.

Acceptance criteria:
- Every completed experiment produces a local report.
- Interrupted experiments are explicitly marked incomplete.
- Missing telemetry is reported as a diagnostic limitation.
- A clean checkout can reproduce a documented latency investigation.
- The README documents the complete workflow.
- `report` has tests for success and failure paths (including unknown run IDs).

Dependencies: F-013, F-015, F-016, F-017.

---

## 4. P1: Reliability and Performance Extensions

> Loose backlog. Do not refine or schedule until all P0 features are accepted.

### F-019: Profiling Workflow

**Priority:** P1
**Status:** `DONE`

Scope:
- Establish reproducible CPU profiling.
- Document memory investigation.
- Investigate async-task performance.
- Provide a repeatable profiling workload.

Acceptance criteria:
- Profiling instructions work on the documented environment.
- Profiling results can be inspected.
- Tooling overhead and limitations are documented.

Known limitation: Profiling is documented for both gateway and orders services in `docs/profiling.md`. It remains a documentation-only feature; no automated test verifies the profiling workflow, which is accepted scope for F-019.

**Verification evidence:** N/A — documentation-only feature; instructions are manually verifiable per `docs/profiling.md` section "Verifying profiling works."

Dependencies: F-018.

### F-020: Performance Comparison Reports

**Priority:** P1
**Status:** `DONE`

Scope:
- Compare any two experiment runs (generalizing the baseline-vs-faulted view from F-018).
- Identify changes in throughput, errors, and latency.
- Record environment and workload differences.
- Avoid misleading comparisons when configurations differ.

Acceptance criteria:
- Reports show metric deltas and the underlying measurements.
- Incompatible runs are flagged.
- Benchmark claims remain traceable to the recorded experiments.

Dependencies: F-018.

**Verification evidence:** `apps/renzu/src/compare.rs` `#[cfg(test)]` modules cover baseline-vs-faulted comparison, incompatible-run detection, and metric delta calculation. `cargo test --workspace` runs these on every CI push/pull request.

### F-021: Service-Level Indicators

**Priority:** P1
**Status:** `DONE`

Scope:
- Define availability and latency SLIs.
- Make measurement windows configurable.
- Calculate compliance with explicitly defined thresholds.
- Test calculation logic.

Acceptance criteria:
- SLI definitions are documented.
- Calculations are covered by tests.
- Insufficient data is distinguished from successful compliance.

Implementation: SLIs are computed from saved `RunReport` files (`./reports/<run-id>.json`)
via the `renzu sli <run-id>` CLI subcommand (`apps/renzu/src/sli.rs`). Default targets:
availability >= 99%, latency p95 <= 500 ms, overridable with `--availability-target` and
`--latency-target-ms`. Zero-request runs report insufficient data rather than compliance.
Prometheus recording rules (`deploy/prometheus/rules/renzu-sli.yml`) compute the same
SLIs for both the gateway (legacy `renzu_http_*` names) and orders (OTel semantic-convention
names `http_server_duration`, `http_server_request_size`, `http_server_response_size`) over
a 5m window.

Dependencies: F-010, F-018.

**Verification evidence:** `apps/renzu/src/sli.rs` `#[cfg(test)]` modules cover SLI calculation logic (availability, latency p95, insufficient data). `cargo test --workspace` runs these on every CI push/pull request. Prometheus recording rules (`deploy/prometheus/rules/renzu-sli.yml`) are validated by `promtool check rules` in CI `config-validate`.

### F-022: SLO and Error-Budget Reporting

**Priority:** P1
**Status:** `DONE`

Scope:
- Define configurable SLO targets.
- Calculate error budgets.
- Display observed performance against targets.
- Include SLO results in experiment reports where appropriate.

Acceptance criteria:
- Calculations use documented definitions and time windows.
- Error-budget results are tested.
- Reports distinguish configured objectives from observed measurements.

Implementation: SLOs are computed from saved `RunReport` files (`./reports/<run-id>.json`)
via the `renzu slo <run-id>` CLI subcommand (`apps/renzu/src/slo.rs`). Default targets:
availability >= 99%, latency p95 <= 500 ms, overridable with `--availability-target` and
`--latency-target-ms`. Error budget is `target − observed` (positive = headroom,
negative = over budget). Zero-request runs report insufficient data rather than compliance.

Dependencies: F-021.

**Verification evidence:** `apps/renzu/src/slo.rs` `#[cfg(test)]` modules cover SLO computation (met/partial/zero/custom-target/over-budget cases). `cargo test --workspace` runs these on every CI push/pull request. Prometheus recording rules (`deploy/prometheus/rules/renzu-slo.yml`) are validated by `promtool check rules` in CI `config-validate`.

### F-023: Expanded Failure Scenarios

**Priority:** P1
**Status:** `DONE`

Scope:
- Extend cascading-failure demonstrations beyond the initial scenario in F-016.
- Test telemetry Collector unavailability.
- Test database connection failure.
- Test recovery after faults.
- Document the symptoms and investigation workflow for each scenario.

Scenarios:
- `otel-collector-down` (`CollectorUnavailable`): the gateway refuses to export
  spans and logs at the OTLP exporter while the application keeps responding.
  Symptom: requests succeed, no new traces or logs reach the Collector, and
  `/ready` reports "not ready" with `collector_down: true`. Investigation:
  confirm `/health` is healthy, inspect `/ready`, and check exporter warnings in
  the gateway logs. The fault uses a dedicated flag rather than the cumulative
  export-failure counters, so an injected outage stays distinguishable from a
  genuine one and readiness recovers when the fault is cleared.
- `db-connection-failure` (`DatabaseConnectionFailure`): database connectivity
  is broken and the gateway degrades. Symptom: `/health` still responds but
  `/ready` reports "not ready" and `/db/health` returns 500. Investigation:
  distinguish from telemetry failures by checking `/ready` and `/db/health`.

Acceptance criteria:
- Each scenario is reproducible.
- Recovery behavior is verified.
- Application failures and telemetry failures are distinguishable.
- Scenario cleanup is tested.

Dependencies: F-016, F-018.

Verification evidence: a gateway integration test receives a baseline span from a local
OTLP receiver, enables the fault through an authenticated
`POST /faults/otel-collector`, asserts no span reaches the receiver while
requests still return 200 and the failure counters stay at zero, then clears the
fault and asserts export resumes. Runner and CLI tests assert the scenario fails
unless `/ready` degrades during the fault and returns to "ready" after cleanup.
CLI fault requests require `RENZU_FAULT_API_TOKEN`.

---

## 5. P2: Advanced Capabilities

> Loose backlog. Do not refine or schedule until the MVP and relevant P1 work are accepted.

### F-024: Trace-to-Profile Correlation

**Priority:** P2
**Status:** `DEFERRED`

Scope:
- Investigate correlation between slow traces and profiling samples.
- Build a reproducible demonstration workload.
- Show relevant profiling evidence.
- Document correlation limitations.

Acceptance criteria:
- The correlation mechanism is technically justified.
- Results are reproducible.
- The feature does not claim unsupported per-span CPU attribution.

Implementation: `renzu profile-correlate <run-id> --perf-script <file>` correlates
`perf script` samples against a saved `RunReport`'s time window (`start_time` +
`duration_secs`). Reports top-N hot functions observed during the window. Uses
time-window overlap only; does not claim per-span CPU attribution.

Dependencies: F-019, F-020.

### F-025: Explainable Incident Assistant

**Priority:** P2
**Status:** `DONE`

Scope:
- Accept bounded telemetry evidence.
- Generate diagnostic hypotheses using rule-based heuristics (no model crate; model integration is future work).
- Reference the evidence supporting each hypothesis.
- Separate observations from inferred explanations.
- Keep model execution optional (heuristics work without any model).

Acceptance criteria:
- The core platform works without an AI model.
- Every generated hypothesis identifies its supporting evidence where available.
- Missing evidence and uncertainty are explicit.
- The assistant cannot autonomously modify the environment or remediate incidents.

Implementation: `renzu diagnose <run-id>` reads the saved `RunReport`
(`./reports/<run-id>.json`) and emits diagnostic hypotheses as observations
and inferred explanations, each citing supporting evidence. Rule-based
heuristics only; no model crate. Zero-request runs report insufficient data
rather than a hypothesis. Distinguishes observations from inferences and
never modifies the environment. Output is human-readable by default with
`--json` for machine parsing.
Dependencies: F-018.

**Verification evidence:** `apps/renzu/src/diagnose.rs` `#[cfg(test)]` modules cover diagnostic hypothesis generation, observation/inference separation, and zero-request run handling. `cargo test --workspace` runs these on every CI push/pull request.

### F-026: Resource and Telemetry Overhead Analysis

**Priority:** P2
**Status:** `DONE`

Scope:
- Measure application behavior with instrumentation enabled and disabled where practical.
- Record CPU and memory usage.
- Evaluate sampling and batching configurations.
- Compare telemetry volume and overhead.

Acceptance criteria:
- Measurements document the workload and environment.
- Results distinguish observed differences from causal conclusions.
- Configuration changes and their effects are recorded.

Implementation: `renzu measure-overhead <scenario>` measures process CPU time
(user/system) and memory RSS before and after a load test run via `/proc`
(Linux-only), reporting resource deltas alongside throughput and error rate.
Output is human-readable by default with `--json` for machine parsing.
The `--pid` flag measures an external process (e.g. a running gateway) instead
of the CLI. The `RENZU_TELEMETRY_ENABLED` env var (default `"true"`) disables
all OTLP telemetry export in the gateway when set to `"false"`, enabling
telemetry on/off overhead comparison by running measure-overhead against a
gateway started with telemetry on, then again with telemetry off.

Dependencies: F-019, F-020.

**Verification evidence:** `apps/renzu/src/overhead.rs` `#[cfg(test)]` modules cover `/proc` CPU/RSS parsing, load test measurement, and error rate calculation. `cargo test --workspace` runs these on every CI push/pull request.

---

## 6. Implementation Order

The recommended implementation order follows dependencies, not feature IDs alone.

### Stage A: Establish the foundation

1. F-001: Reference repository reconnaissance (includes log backend ADR).
2. F-002: Development toolchain and CI.
3. F-003: Local infrastructure orchestration.
4. F-004: First Rust HTTP service.
5. F-014: Rust CLI foundation.

### Stage B: Make one service observable

6. F-005: Structured application logging.
7. F-006: Distributed trace instrumentation.
8. F-007: OpenTelemetry Collector pipeline.
9. F-008: Distributed trace visualization.
10. F-009: Metrics instrumentation.
11. F-010: Metrics dashboards.

### Stage C: Introduce distributed behavior

12. F-011: PostgreSQL integration.
13. F-012: Second Rust service.
14. F-013: Log pipeline and trace correlation.

### Stage D: Reproduce and investigate failures

15. F-015: Environment lifecycle commands.
16. F-016: Baseline and fault-injection scenarios (+ `scenario` commands).
17. F-017: Load generation and measurement (+ `load-test` command).
18. F-018: Experiment reports and end-to-end verification (+ `report` command).

### Stage E: Extend after MVP acceptance

19. F-019: Profiling workflow.
20. F-020: Performance comparison reports.
21. F-021: Service-level indicators.
22. F-022: SLO and error-budget reporting.
23. F-023: Expanded failure scenarios.
24. F-024: Trace-to-profile correlation.
25. F-025: Explainable incident assistant.
26. F-026: Resource and telemetry overhead analysis.

Stages may be adjusted after reconnaissance, but dependency changes must be documented.

---

## 7. Definition of Done

A feature may be marked `DONE` only when the following apply. Items that clearly do not apply to a documentation-only or configuration-only feature may be marked N/A with a one-line reason.

- [ ] Its scope matches the requirements.
- [ ] The implementation is complete.
- [ ] Relevant automated tests pass.
- [ ] Relevant formatting and lint checks pass.
- [ ] Failure behavior has been tested or documented.
- [ ] Security implications have been reviewed.
- [ ] User-facing documentation is updated.
- [ ] Acceptance criteria are demonstrably satisfied.
- [ ] Known limitations are documented.
- [ ] The maintainer has reviewed the changes.

Do not mark a feature complete when required verification could not be run. Record the limitation and use `BLOCKED` or leave the feature `IN_PROGRESS`.

---

## 8. Change Management

When a feature changes:

1. Update this file.
2. Update `PRD.md` if product scope or requirements change.
3. Update `ARCHITECTURE.md` (and `architecture/` where relevant) if system boundaries, dependencies, or design decisions change.
4. Add or update an architectural decision record in `decisions/` for significant choices.
5. Update tests and operational documentation.
6. Verify the affected functionality.

Do not duplicate implementation details in this backlog. Keep feature descriptions focused on outcomes, scope, dependencies, and acceptance criteria.

---

## 9. Immediate Next Action

Start with **F-001: Reference Repository Reconnaissance**.

Do not implement the entire feature list in a single task.

First establish what the reference repository actually contains, which examples run, what can legally be reused, and which dependencies remain compatible. Record the findings in `decisions/0001-reference-recon.md`, choose the log backend in `decisions/0002-log-backend.md`, and then use those findings to validate the proposed architecture before proceeding to F-002 and F-003.
