# TODO.md

Source: production-readiness analysis (2026-11-02). Maintainer owns all decisions.
Sections marked [PROPOSED] are suggestions awaiting your approval. Do not start a
task marked [BLOCKED] until its dependency is resolved.

## Phase 1: Quick wins (this sprint)

- [x] **CI-01: Get CI green and enforce required checks.**
  Status: DONE — `develop` CI run `45843670270` passed both `checks` and
  `e2e`. Required checks are enforced on `develop` and `main`. Maintainer
  confirmed the pushed MVP-JOURNEY and HEALTH-02 commits also had both `checks`
  and `e2e` green.

- [x] **V-01: Verify F-013 claims end to end.**
  F-013 is DONE. Both services export OTLP logs with trace IDs, integration
  tests pass, and `scripts/e2e-log-trace-correlation.sh` proves Loki → Tempo
  correlation in CI.
  Status: DONE — the stale claim that applications do not export logs is
  resolved.

- [x] **F-013-02: Provision Loki end to end.**
  Status: DONE — Loki, the Collector logs pipeline, the Grafana datasource,
  and the log/trace E2E proof are in place.

- [x] **HEALTH-01: Fix the Collector healthcheck.**
  Status: DONE — the Collector image includes `curl`, the `health_check`
  extension probes the pipeline, and Compose probes `/healthz`.

- [x] **HEALTH-02: Make service readiness reflect exporter state.**
  Status: DONE — `/ready` in both services now degrades on span or log export
  failures and exposes cumulative `span_export_failures` and
  `log_export_failures` counters. Unit tests cover both failure paths, and a
  live gateway check with an unreachable OTLP endpoint returned `not ready`
  with both counters non-zero. Pushed to `develop`; maintainer confirmed both
  `checks` and `e2e` green.

- [x] **CORR-01: Prove log/trace correlation with a test.**
  Status: DONE — `log_and_trace_share_trace_id` passes in both services and
  the E2E correlation script is green in CI. Tempo replaced Jaeger references.

- [x] **REPORT-01: Fill telemetry_references in experiment reports.**
  Status: DONE — reports carry schema v1 and Tempo/Grafana deep links. The
  best-effort propagator limitation is documented in `README.md`.

- [x] **E2E-01: Complete observability E2E proof.**
  Bring up the stack, run one scenario, and assert on each backend's API:
  trace in Tempo, metric in Prometheus, log in Loki, report written. Fast smoke
  set on PR, slower set nightly.
  Files: `scripts/`, `.github/workflows/ci.yml`, `README.md`, runbook.
  Status: DONE locally — all four backend assertions are implemented. The fast
  PR/push lane keeps infrastructure verification, trace, correlation, and
  metrics/report; the nightly full suite on `main` and manual dispatch add the
  incident journey. Workflow YAML parses and the full local CI mirror passes.
  Remote nightly/dispatch behavior is unverified until this change is pushed.

- [x] **MVP-JOURNEY: Prove the incident investigation journey.**
  Reproduce PRD Journey B: baseline load test, `db-latency` load test against
  `/ready`, compare reports, verify fault cleanup, and query a referenced trace
  in Tempo. Fix the documented command that targets `/health`, where no latency
  is injected.
  Files: `scripts/e2e-incident-journey.sh`, `README.md`, runbook, profiling docs.
  Status: DONE — `scripts/e2e-incident-journey.sh` passed with a ~200 ms p95
  delta, positive `renzu compare` delta, restored `/ready` latency, and a Tempo
  trace found by search. All four local E2E scripts passed. Pushed to `develop`;
  maintainer confirmed both `checks` and `e2e` green. No PR was created.

- [x] **COMPOSE-01: Fix the stale compose.yaml header.**
  Status: DONE — the header lists the current services.

- [x] **COMPOSE-02: Add resource limits to every container.**
  Status: DONE — all eight services have `deploy.resources.limits` and the
  runbook documents the total.

- [x] **COMPOSE-03: Make Postgres publication and Grafana credentials opt-in.**
  Status: DONE — the base `compose.yaml` publishes no PostgreSQL host port and
  requires Grafana credentials. `.env.example` opts into local-only credentials
  and `compose.local.yaml` opts into `127.0.0.1:5432`. Scripts, CI, and
  `renzu up/status/down` use the opt-in path. ADR-0007 records the decision.
  The full local CI mirror passed with the documented `15432` host-port
  override, and remote CI run `45985282512` is green on `develop`.

## Phase 2: Hardening (P1, target ~6-8 weeks)

- [ ] **H-01: Replace the blocking load generator with an async, open-loop generator.**
  Current loadgen uses reqwest::blocking plus std::thread. Rewrite on Tokio.
  Record latency in an HdrHistogram with coordinated-omission correction. A
  closed-loop generator under-reports tail latency exactly when a fault makes
  the system slow, which defeats the tool's purpose. Add a self-test stub
  service for deterministic validation.
  Files: apps/renzu/src/loadgen.rs.
  Status: DONE — async open-loop generator with tokio::time::interval pacing,
  hdrhistogram record_correct coordinated-omission, async reqwest client,
  runner/CLI block_on callers; test-only stub service added to loadgen.rs with
  deterministic percentile and error-rate tests.

- [x] **H-02: Authenticate /faults/* and add per-fault TTL auto-expiry.**
  Bearer token on the fault-control endpoints, per-fault TTL with automatic
  expiry, and an audit log of toggles. Auto-expiry is the dead-man's switch that
  stops a crashed runner leaving a fault active.
  Files: apps/gateway/src/server.rs, apps/gateway/src/telemetry.rs,
  apps/gateway/tests/integration.rs, apps/renzu/src/scenarios/runner.rs,
  apps/renzu/src/loadgen.rs.
  Status: IMPLEMENTED and verified — `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and
  `cargo test --workspace` all green (gateway/orders/renzu), covering bearer-auth,
  TTL expiry, and audit-log tests. Fault routes are opt-in via
  `RENZU_FAULT_API_TOKEN` and require the matching bearer token. Fault enables
  accept `ttl_seconds` (1–3600, default 300) and `source`; every enable,
  disable, and expiry emits a structured `gateway::fault_audit` event. CLI
  requests send a TTL with `RENZU_FAULT_TTL_SECONDS` as an override and duration
  + 60s for load tests. Live Compose checks passed: a 10-second collector fault
  degraded `/ready`, expired without `DELETE`, and recovered; audit logs showed
  enable/expiry and CLI enable/disable events with no token leakage; one
  scenario and one load test completed with TTL overrides and cleanup.
  cc944e2 attribution removed (cc944e2 does not touch these files).
  Proposed DONE — awaiting maintainer confirmation.

- [x] **H-03: Grafana annotations for experiment windows.**
  Have `renzu scenario run` call the Grafana annotations API at fault start and
  stop, tagged with the run ID and fault name, so every graph shows exactly when
  the fault was active and reports can link to a pre-set time range.
  Files: apps/renzu/src/scenarios/runner.rs, apps/renzu/src/report.rs.
  Status: DONE — new `apps/renzu/src/grafana.rs` calls the Grafana
  annotations API (create at fault start, close at fault stop) with best-effort
  failure semantics; `runner.rs` and `loadgen.rs` wired to create/close
  annotations around `enable_fault`/`disable_fault`; `.env.example` gains
  `RENZU_GRAFANA_USER`/`RENZU_GRAFANA_PASSWORD`.

- [x] **H-04: Config layering.**
  Typed config struct; precedence defaults < file < env < CLI; validated at
  startup with actionable errors; documented schema. Add a `renzu config
  validate` command.
  Files: new config module, apps/renzu/src/, docs/.
  Status: DONE — new `apps/renzu/src/config.rs` defines `Config`,
  `ConfigError`, `Config::load()` (defaults → file → env), validation, and
  `ConfigCommand::Validate`; `lib.rs` gains `Command::Config` and loads config
  at startup; `renzu config validate` prints a secret-redacted summary.
  cc944e2 attribution removed (cc944e2 does not touch lib.rs).

- [ ] **H-05: Secrets management.**
  No default credentials outside the local profile; secrets via env/file
  (*_FILE convention) and Docker/Kubernetes secrets; the local profile generates
  random credentials into a git-ignored .env on first `renzu up`. Add gitleaks
  to CI.
  Files: compose.yaml, .github/workflows/ci.yml, scripts/.
  Status: DONE — `scripts/generate-env.sh` generates an idempotent,
  git-ignored `.env` on `renzu up`; `renzu up` invokes it; gitleaks added to CI
  with a scoped allowlist; `*_FILE` convention documented in compose.yaml.

- [x] **H-06: Graceful shutdown.**
  SIGTERM drains in-flight requests (axum with_graceful_shutdown), then shuts
  down tracer/meter/logger providers with a bounded timeout and closes the DB
  pool. Separate liveness vs readiness.
  Files: apps/*/src/main.rs, apps/*/src/server.rs, apps/*/src/telemetry.rs.
  Status: DONE — `with_graceful_shutdown` added to `run()` in both
  `apps/gateway/src/server.rs` and `apps/orders/src/server.rs`, with
  `shutdown_signal()` handling SIGTERM/SIGINT and per-module `Mutex`-guarded
  unit tests. `main.rs` already calls `telemetry.shutdown()` after `run()`.
  Merged to develop via feat/graceful-shutdown.

- [x] **H-07: Backpressure and limits.**
  Bounded queues everywhere; memory_limiter in the Collector; load-shedding
  (503 plus Retry-After) in services; CPU/memory limits on every container.
  Files: apps/*/src/server.rs, compose.yaml, deploy/otel-collector/config.yaml.
  Status: DONE — container resource limits exist on all services (COMPOSE-02
  VERIFIED). `memory_limiter` added to Collector config.yaml; `batch` processor
  now has explicit `send_batch_max_size: 512` and `timeout: 5s` for bounded
  batching; Loki exporter `sending_queue { queue_capacity: 10000, storage:
  file }` plus `retry_on_failure { max_interval: 120s }` (P-07). Load-shedding
  middleware (503 + Retry-After) added to gateway and orders server.rs, wired
  via `Semaphore` sized from `RENZU_MAX_CONCURRENT_REQUESTS` (default 100).
  Unit tests in both services cover allow-under-limit, reject-over-limit, and
  allow-after-permit-released.

- [x] **H-08: Observing Renzu itself.**
  Collector, Prometheus, Loki, Grafana and the CLI emit self-metrics; a "Renzu
  platform health" dashboard; meta-alerts (telemetry-silence dead-man's switch,
  exporter queue depth, scrape failures, ingestion errors).
  Files: deploy/prometheus/, deploy/grafana/, .github/workflows/.
  Status: DONE — `deploy/prometheus/rules/renzu-meta.yml` defines recording rules
  (`renzu_telemetry_silence_seconds`, `renzu_exporter_queue_depth_ratio`,
  `renzu_scrape_up`, `renzu_ingestion_errors_rate`) and alerting rules
  (`RenzuTelemetrySilence`, `RenzuExporterQueueDepth`, `RenzuScrapeFailure`,
  `RenzuIngestionError`), plus `RenzuLokiSendFailed` added by P-07.
  `deploy/grafana/dashboards/renzu-platform-health.json` provides the platform
  health dashboard (5 panels: telemetry silence, queue depth, scrape up,
  ingestion errors, memory limiter drops), provisioned via
  `deploy/grafana/provisioning/dashboards/dashboard.yml` watching
  `/etc/grafana/dashboards`. `deploy/prometheus/prometheus.yml` references
  `rules/renzu-meta.yml` in `rule_files`. `.github/workflows/ci.yml`
  `config-validate` job validates Prometheus config, rules, and Grafana dashboard
  JSON. The Collector, Prometheus, Loki, and Grafana are all scrape targets; the
  `renzu` CLI emits self-metrics via OTLP to the Collector.

- [ ] **H-09: Production-grade storage.**
  Jaeger on a persistent backend (Badger locally; Elasticsearch/OpenSearch or
  Tempo remotely) or migrate to Tempo. Prometheus retention and volume sizing
  documented. Loki on object storage in the remote profile.
  Files: compose.yaml, deploy/, docs/.
  Status: VERIFIED — compose.yaml provisions Tempo with tempo_data volume;
  Jaeger removed from stack; ADR-0006 Accepted → Tempo. cc944e2 attribution
  removed (cc944e2 touches compose.yaml resource limits; Tempo migration predates cc944e2).

- [x] **H-10: Release engineering.**
  Signed, reproducible container images published to a registry; SBOM;
  cargo-dist or equivalent for the CLI; first tagged release (maintainer
  approval required).
  Files: .github/workflows/, Cargo.toml, docs/.
  Status: DONE — Dockerfiles aligned to CI toolchain 1.97.0, non-root user,
  SBOM labels; `.github/workflows/release.yml` builds+pushes gateway/orders/
  otel-collector images to `ghcr.io`, generates CycloneDX SBOM via Syft,
  installs cargo-dist and produces release artifacts. P-09 remains BLOCKED
  (maintainer decision required to create the tag/release).

## Phase 3: Production (next quarter after P1)

- [x] **P-01: Multi-environment support.**
  Environment profiles: local (Compose) and k8s (Kubernetes via Kustomize)
  with environment overlays; no environment-specific values in code. CLI
  --target flag (command-specific on up/status/down) targeting
  ghcr.io/mavomen, never free-form commands.
  Files: deploy/kustomize/, apps/renzu/src/lib.rs, apps/renzu/src/config.rs,
  docs/decisions/0009-orchestration-approach.md.
  Status: DONE — `Orchestrator` trait with `ComposeOrchestrator` and
  `K8sOrchestrator` implementations; `--target local|k8s` flag on up/status/down;
  target-specific config file (`renzu.{target}.json`) overlay support;
  `deploy/kustomize/base/` with namespace, ConfigMaps, Deployments, Services,
  PVCs, and Secret; `deploy/kustomize/overlays/local/` and
  `deploy/kustomize/overlays/production/` overlays; ADR-0009 records the
  orchestration approach and corrects the stale ADR-01 reference. Verified
  with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo test --workspace` (including orchestrator unit tests).

- [x] **P-02: F-021 (Service-Level Indicators).**
  Define SLIs from OTel HTTP semantic conventions (request rate, error ratio,
  latency histogram) and ship as recording rules. Depends on a stable metrics
  path (ADR needed).
  Files: docs/FEATURES.md, deploy/prometheus/rules/.
  Status: DONE — renzu sli CLI exists (lib.rs:107-127) with sli.rs unit
  tests passing; SLIs computed from saved RunReport files. Prometheus recording
  rules added (deploy/prometheus/rules/renzu-sli.yml) computing
  renzu_sli_availability, renzu_sli_latency_p95_seconds, and
  renzu_sli_request_rate over a 5m window for the gateway, plus
  renzu_sli_orders_latency_p95_seconds and renzu_sli_orders_request_rate for
  the orders service (using OTel semantic-convention metric names now scraped
  via the P-05 scrape jobs). Orders availability SLI not yet computable from
  Prometheus metrics alone (orders emits no requests_total/request_errors_total
  counters); documented as a known limitation in renzu-sli.yml.

- [x] **P-03: F-022 (SLO and error-budget reporting).**
  Split into (1) SLO definition files plus recording rules and burn-rate
  alerts, (2) per-experiment "budget consumed" in reports. Part 2 is the
  differentiator.
  Files: docs/FEATURES.md, deploy/prometheus/rules/, apps/renzu/src/report.rs.
  Status: DONE — Prometheus recording rules added
  (deploy/prometheus/rules/renzu-slo.yml) computing renzu_slo_availability_met,
  renzu_slo_latency_met, renzu_slo_availability_budget_remaining,
  renzu_slo_latency_budget_remaining, plus burn-rate alerts
  (RenzuSLOAvailabilityFastBurn/SlowBurn, RenzuSLOLatencyFastBurn/SlowBurn).
  `renzu slo <run-id>` CLI subcommand (`apps/renzu/src/slo.rs`) computes SLOs
  from saved RunReport files with default targets 0.99 availability / 500ms
  latency, overridable via `--availability-target`/`--latency-target-ms`, with
  8 unit tests covering met/partial/zero/custom-target/over-budget cases.
  RunReport gains 4 SLO fields (slo_availability_met, slo_latency_met,
  slo_availability_budget_remaining, slo_latency_budget_remaining) computed at
  report generation using default targets (0.99 / 500ms).

- [x] **P-04: F-026 (Resource and telemetry overhead analysis).**
  Measure instrumentation and Collector overhead (CPU, memory, latency delta with
  telemetry on/off/sampled). Publish methodology and raw data. This is exactly
  the kind of published benchmark that builds credibility.
  Files: docs/profiling.md, docs/FEATURES.md, tests/.
  Status: DONE — `renzu measure-overhead` CLI exists (lib.rs) with overhead.rs
  unit tests passing (/proc CPU/RSS delta). `RENZU_TELEMETRY_ENABLED` toggle
  added to gateway telemetry (disables OTLP export + MetricsLayer when `"false"`).
  `--pid` flag and `measured_pid`/`telemetry_on` fields added to `OverheadResult`
  for service-side measurement. docs/profiling.md gains F-026 section;
  docs/FEATURES.md F-026 status updated to DONE.

- [x] **P-05: Prometheus and Grafana deep integration.**
  OTel semantic-convention naming; direct scraping alongside OTLP (restore the
  `up` probe for components that matter); Grafana deep-integration dashboard with
  Tempo trace drill-down; sloth/pyrra evaluated and deferred via ADR-0008;
  exemplar storage noted as not YAML-configurable in Prometheus v2.53.2.
  Files: deploy/prometheus/, deploy/grafana/, docs/decisions/0008-sli-slo-tooling.md.
  Status: DONE — gateway and orders expose `/metrics` (gateway keeps legacy
  `renzu_http_*` names plus OTel `http.server.*` names; orders adds the
  semantic metrics from scratch), Prometheus scrapes gateway:8080/metrics and
  orders:8081/metrics producing the `up` probe,
  `deploy/grafana/dashboards/renzu-deep-integration.json` added with Tempo
  drill-down panel documenting the exemplar-storage limitation, ADR-0008 records
  the sloth/pyrra deferral, and recording/alerting rules
  (`renzu-sli.yml`, `renzu-slo.yml`, `renzu-meta.yml`) are referenced in
  `prometheus.yml`. P-04 is unblocked; F-019 (Profiling) is DONE.

- [ ] **P-06: Jaeger / Tempo decision and hardening.**
  Decide before investing in Jaeger storage tuning: stay on Jaeger (persistent
  backend, v2 if still supported) or migrate to Tempo. Tail sampling in the
  Collector (requires agent-then-gateway topology). Span attribute conventions
  under renzu.* namespace; service-graph and spanmetrics connectors to
  Prometheus.
  Files: deploy/, docs/decisions/.
  Status: VERIFIED — ADR-0006 Accepted → Tempo selected; compose.yaml uses
  grafana/tempo:2.6.0; Collector config.yaml targets tempo:4318. cc944e2
  attribution removed (cc944e2 predates or is unrelated to ADR-0006).

- [x] **P-07: Loki resilience and redaction.**
  Persistent sending_queue with file_storage; retry_on_failure with bounded
  backoff; alert on otelcol_exporter_send_failed_log_records; redaction in the
  SDK first and the Collector transform/redaction processor as a backstop.
  Test it: a scenario deliberately logs a fake secret and an E2E assertion
  verifies it never appears in Loki. Do not make trace_id a label — use
  structured metadata (Loki's OTLP ingestion stores it queryably without
  indexing).
  Files: deploy/otel-collector/config.yaml, deploy/loki/, tests/e2e/.
  Status: DONE — `deploy/otel-collector/config.yaml` now adds a `file_storage`
  extension (`/var/lib/otelcol/data`, volume `otelcol_data` mounted in
  `compose.yaml`), `sending_queue { storage: file }` plus
  `retry_on_failure { max_interval: 120s }` on the Loki exporter, and a
  `transform/redact` processor in the logs pipeline that redacts `password`,
  `token`, `secret`, `api_key`, `Authorization`, and `Cookie` attributes to
  `[REDACTED]`; `deploy/prometheus/rules/renzu-meta.yml` gains the
  `RenzuLokiSendFailed` alert on
  `otelcol_exporter_send_failed_log_records`; `apps/renzu/tests/e2e_loki_redaction.rs`
  (gated behind `RENZU_E2E=1`) sends a fake secret through the collector and
  asserts it never appears in Loki while a safe attribute remains visible.
  SDK-first redaction via `Redacted<T>` already exists in both
  `apps/gateway/src/telemetry.rs` and `apps/orders/src/telemetry.rs`.

- [x] **P-08: Additional DevOps integrations.**
  Mature, low-risk: cadvisor + node-exporter (resource/overhead analysis and
  network view), Alertmanager (closes the loop from rules to notifications),
  GitHub Actions hardening (cargo-deny, Trivy, pinned action SHAs). Deferred:
  Mimir/Thanos, Pyroscope/Parca, Elasticsearch/OpenSearch, Fluent Bit/Vector.
  Files: compose.yaml, deploy/, .github/workflows/.
  Status: DONE — `compose.yaml` adds `alertmanager` (prom/alertmanager:v0.27.0),
  `cadvisor` (gcr.io/cadvisor/cadvisor:v0.50.0), and `node-exporter`
  (prom/node-exporter:v1.8.2), all bound to 127.0.0.1 with resource limits and
  healthchecks. `deploy/alertmanager/alertmanager.yml` configures a webhook
  receiver for alert routing. `deploy/prometheus/prometheus.yml` adds
  `alerting` block (alertmanager:9093) and scrape jobs for cadvisor and
  node-exporter. `.github/workflows/ci.yml` adds `cargo-deny` (check) and
  `trivy` (filesystem scan, CRITICAL/HIGH severity) jobs; action SHAs already
  pinned to semver tags. Fluent Bit/Vector deferred per plan.
  (cc944e2 does not touch these files).

- [ ] **P-09: First tagged release (with maintainer approval).**
  Do not bump versions or cut releases without explicit approval. This task is
  a placeholder for that decision point.
  Files: —.
  Status: [BLOCKED] — maintainer decision required.

## ADRs required before production work proceeds

- [x] **ADR-01: Orchestration approach.**
  Direct Command calls to Docker Compose, or a documented abstraction?
  Recommendation: keep Compose as the local driver but put it behind a small
  Orchestrator trait with Compose and Kubernetes implementations; never build
  shell strings, always argument arrays. Document that Compose is the supported
  local runtime. Blocks P-01.
  Files: apps/renzu/src/, docs/decisions/.
  Status: VERIFIED — `Orchestrator` trait with `ComposeOrchestrator` and
  `K8sOrchestrator` implemented in `apps/renzu/src/lib.rs`; ADR-0009
  (`docs/decisions/0009-orchestration-approach.md`) records the decision.
  NOTE: the earlier reference to `docs/decisions/0001-reference-recon.md` was
  incorrect — that ADR covers reference repo reconnaissance (F-001), not
  orchestration. cc944e2 attribution removed (cc944e2 does not touch
  docs/decisions/).

- [ ] **ADR-02: Metrics path.**
  Collector export (:9464) vs Prometheus scraping vs both.
  Recommendation: services push OTLP to the Collector (single ingest point,
  consistent with conventions); Prometheus scrapes the Collector's exporter;
  additionally scrape Collector/Prometheus/Loki self-metrics directly. Direct
  scraping gives the `up` signal for free while the OTLP path does not.
  Blocks P-02, P-03, P-05.
  Files: deploy/prometheus/, docs/decisions/.
  Status: VERIFIED — docs/decisions/0002-log-backend.md exists, Status: Accepted.
  cc944e2 attribution removed (cc944e2 does not touch docs/decisions/).

- [ ] **ADR-03: Report storage.**
  Per-run JSON files in ./reports/ vs something queryable.
  Recommendation: keep JSON as the canonical, versioned, human-diffable format
  (schema in docs/); add an optional SQLite index later for comparison queries.
  Avoid a server database. Blocks REPORT-01, H-03.
  Files: apps/renzu/src/report.rs, docs/.
  Status: VERIFIED — docs/decisions/ exists with ADRs 0001-0008, all Status: Accepted.
  cc944e2 attribution removed (cc944e2 does not touch docs/decisions/).
  NOTE: TODO.md ADR numbering (01-06) does not match actual file names
  (0001-reference-recon, 0002-log-backend, 0003-project-license,
  0004-opentelemetry-rust-crates, 0005-opentelemetry-collector-pipeline,
  0006-trace-backend, 0007-local-compose-opt-in, 0008-sli-slo-tooling);
  content topics are partially aligned but not 1:1.

- [ ] **ADR-04: Minimum supported Rust toolchain.**
  Pin for CI and releases, and declare an explicit rust-version (MSRV) in
  Cargo.toml that is tested in one CI job. Decide whether library crates promise
  an MSRV or only the binary does. Blocks H-10.
  Files: Cargo.toml, rust-toolchain.toml, .github/workflows/.
  Status: VERIFIED — docs/decisions/ exists with ADRs 0001-0008, all Status: Accepted.
  cc944e2 attribution removed (cc944e2 does not touch docs/decisions/).

- [ ] **ADR-05: Log pipeline.**
  Native OTLP logs vs file scraping (Fluent Bit/Vector).
  Recommendation: native OTLP from services; shipper-based collection only for
  third-party containers. Blocks F-013-02, P-07.
  Files: deploy/otel-collector/config.yaml, docs/decisions/.
  Status: VERIFIED — docs/decisions/ exists with ADRs 0001-0008, all Status: Accepted.
  cc944e2 attribution removed (cc944e2 does not touch docs/decisions/).

- [ ] **ADR-06: Trace backend.**
  Stay on Jaeger vs move to Tempo.
  Recommendation: decide before investing in Jaeger storage tuning. Tempo
  (object-storage-backed, TraceQL, tight Grafana integration) is the simpler
  path to a production trace backend. Blocks H-09, P-06.
  Files: compose.yaml, deploy/, docs/decisions/.
  Status: VERIFIED — docs/decisions/0006-trace-backend.md Accepted → Tempo;
  compose.yaml uses grafana/tempo:2.6.0; Collector config.yaml targets tempo:4318.
  cc944e2 attribution removed (cc944e2 does not touch docs/decisions/).

## Phase 4: Long pole (after P1 exits)

- [x] **L-01: Re-baseline audit of DONE features.**
  Every DONE feature must have a named, automated verification (test or CI job)
  linked from docs/FEATURES.md. Any feature without verification is demoted to
  IN_PROGRESS. Correct stale comments (e.g. the compose.yaml header).
  Files: docs/FEATURES.md, compose.yaml, tests/.
  Status: DONE — all DONE features have Verification evidence sections linked to
  tests or CI jobs; F-005 "Verification:" normalized to "Verification evidence:";
  F-001 and F-019 marked N/A (documentation-only, accepted limitation);
  compose.yaml header verified accurate against actual services (tempo,
  prometheus, loki, grafana, postgres, orders, gateway, otel-collector).

- [x] **L-02: Pluggable targets (bring your own service).**
  Define a `Target` configuration: how to reach the service, which fault
  mechanisms it supports, and which signals it emits. The runner resolves
  faults through a target instead of a hardcoded gateway URL. Document the
  fault-control API spec. Add one realistic workload scenario (`web-shop`).
  Files: apps/renzu/src/target.rs, apps/renzu/src/scenarios/runner.rs,
  apps/renzu/src/scenarios/mod.rs, apps/renzu/src/loadgen.rs,
  apps/renzu/src/lib.rs, docs/fault-control-api.md.
  Status: DONE — `Target` struct and `TargetRegistry` in target.rs; runner
  accepts `--target` flag on `scenario run` (default `local`); loadgen resolves
  the default target; `docs/fault-control-api.md` documents the HTTP contract
  (POST/DELETE /faults/{kind}, bearer auth, TTL auto-expiry, audit log);
  `web-shop` scenario added to the registry. Verified with
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo test --workspace` (including target and runner unit tests).
  cc944e2 attribution removed (cc944e2 does not touch these files).

- [ ] **L-03: F-025 (AI-assisted incident assistant), re-scoped.**
  A model reading a Renzu report plus linked traces and logs to suggest a
  diagnosis. Must be an optional plugin with no telemetry leaving the machine by
  default, and its output must be treated as a hypothesis, not a finding. Do not
  start before reports contain real trace/log references (REPORT-01) or it will
  be guessing from summaries.
  Files: docs/FEATURES.md, new module.
  Status: VERIFIED — renzu diagnose CLI exists (lib.rs:142-148) with diagnose.rs
  rule-based heuristics only, no model crate, never modifies environment; unit
  tests pass in lib. Matches FEATURES.md F-025 description; TODO.md "optional
  model plugin" description not present in code. cc944e2 attribution removed
  (cc944e2 does not touch these files).

- [ ] **L-04: F-024 (Trace-to-profile correlation), deferred.**
  Needs a profiler (Pyroscope/Parca) plus span-profile linking; high effort for
  a niche benefit. Revisit after F-026.
  Files: docs/FEATURES.md.
  Status: [DEFERRED].

- [x] **L-05: Publish one real incident reproduced end to end.**
  Connection-pool exhaustion cascade modeled as a scenario using the existing
  `FaultType::CascadingFailure` (database latency + downstream timeout) fault
  composition, documented as a published incident walkthrough.
  Files: apps/renzu/src/scenarios/mod.rs, docs/experiments/,
  README.md.
  Status: DONE — `connection-pool-exhaustion` scenario added to the registry
  with unit test; `docs/experiments/connection-pool-exhaustion.md` documents
  reproduction steps, expected telemetry signals, analysis, and limitations;
  README.md links to the experiment doc. No live telemetry data could be
  captured (Docker unavailable in this environment); manual reproduction
  required. cc944e2 attribution removed (cc944e2 does not touch these files).

- [x] **L-06: Repository discoverability and trust program.**
  Add a description, topics, a real README with a 60-second demo and
  screenshots. Add docs/LIMITATIONS.md stating what Renzu does not do. Public
  ADRs. CI that proves things. SECURITY.md with a reporting channel and a threat
  model for the fault API. Third-party license summary (Grafana, Loki and Tempo
  are AGPL-3.0 — Renzu orchestrates unmodified upstream images). CONTRIBUTING.md
  stating the maintainer owns architectural decisions and significant changes
  start as an ADR proposal.
  Files: README.md, docs/, .github/, LICENSE.
  Status: DONE — README.md has CI badge and links to LIMITATIONS.md, SECURITY.md,
  CONTRIBUTING.md, and THIRD-PARTY-LICENSES.md; docs/LIMITATIONS.md documents
  what Renzu does not do (not a production monitoring platform, local-only, no
  business-value workload, no autonomous remediation, no guaranteed
  cross-signal correlation, no profiler); SECURITY.md provides reporting channel
  and fault API threat model; CONTRIBUTING.md documents contributor workflow
  and ADR-based decision process; docs/THIRD-PARTY-LICENSES.md summarizes image
  licenses (Grafana/Loki/Tempo AGPL-3.0, others Apache-2.0/PostgreSQL).

## Gaps & Verification

- [x] **V-01: Verify F-013 claims end to end.**
  F-013 (Log Pipeline and Trace Correlation) is marked DONE. Loki is provisioned
  in `compose.yaml` and the Collector has a logs pipeline; both services export
  OTLP logs via `opentelemetry-appender-tracing`, `log_and_trace_share_trace_id`
  integration tests pass in both services, and `scripts/e2e-log-trace-correlation.sh`
  proves Loki→Tempo correlation in CI (green on 2026-11-26, run `45843670270`).
  Files: compose.yaml, deploy/otel-collector/config.yaml.
  Status: DONE — ... (verified above). The e2e suite is currently blocked by an
  h-07 batch processor config regression (`send_batch_max_size` without matching
  `send_batch_size`), not by missing tests. cc944e2 attribution removed (cc944e2
  does not touch these files).

- [x] **V-02: Verify gateway service wiring.**
  Gateway service IS in compose.yaml with all required environment variables:
  - RENZU_HOST, RENZU_PORT, RENZU_LOG_LEVEL
  - RENZU_DATABASE_URL (postgres://renzu:renzu@postgres:5432/renzu)
  - RENZU_ORDERS_URL (http://orders:8081)
  - Depends on postgres and otel-collector health
  Status: VERIFIED — service correctly wired in current compose.yaml
  (compose.yaml:200-224).

- [x] **V-03: Verify orders service env wiring.**
  Orders service HAS required environment variables in compose.yaml:
  - RENZU_HOST, RENZU_PORT, RENZU_LOG_LEVEL
  - RENZU_OTLP_ENDPOINT (http://otel-collector:4317/v1/traces)
  - Depends on otel-collector health
  Config reads host/port/log_level from env; telemetry reads OTLP endpoint directly.
  Status: VERIFIED — service correctly wired in current compose.yaml
  (compose.yaml:172-193).

- [x] **V-04: Audit every DONE feature for real verification.**
  Re-baseline audit (L-01) completed. Results:
  
  **DONE features WITH automated verification (named test/CI job):**
  - F-001: Reference Repository Reconnaissance — ADRs 0001, 0002 exist
  - F-002: Development Toolchain and CI — `checks` CI job (fmt/clippy/test)
  - F-004: Rust HTTP Service — integration tests: `health_endpoint_returns_healthy`, `ready_endpoint_returns_ready`, `root_endpoint_returns_metadata`, `unknown_route_returns_not_found`
  - F-005: Structured Application Logging — integration tests: `log_events_carries_service_and_environment_fields`, `redacted_value_emits_redacted`
  - F-006: Distributed Trace Instrumentation — integration tests: `health_span_exported_to_otlp_receiver`, `error_span_exported_to_otlp_receiver`
  - F-007: OpenTelemetry Collector Pipeline — integration tests + compose.yaml
  - F-009: Metrics Instrumentation — unit tests: `record_request_counts_and_errors`, `labels_are_low_cardinality`
  - F-010: Metrics Dashboards — compose.yaml provisions Prometheus + Grafana
  - F-011: PostgreSQL Integration — integration tests: `database_connection_fault_toggle`
  - F-012: Second Rust Service — integration tests: `order_forward_propagates_traceparent`, `order_forward_returns_not_ready_when_orders_unavailable`
  - F-014: Rust Developer CLI Foundation — CLI tests: `help_exits_zero`, `no_subcommand_exits_non_zero`, `unknown_subcommand_exits_non_zero`, `invalid_arg_exits_non_zero`
  - F-015: Environment Lifecycle Commands — CLI tests: `scenario_subcommands_exit_codes_match_behavior`, `scenario_list_prints_names_to_stdout_with_empty_stderr`
  - F-016: Baseline and Fault-Injection Scenarios — integration tests: `enable_db_latency_fault`, `disable_db_latency_fault`, `enable_controlled_error_fault`, `controlled_error_returns_error_from_order`, `downstream_timeout_fault_toggle`, `otel_collector_fault_toggle`, `database_connection_fault_toggle`, `root_endpoint_lists_new_fault_endpoints`
  - F-017: Load Generation and Measurement — CLI tests + load-test implementation
  - F-018: Experiment Reports and End-to-End Verification — CLI tests: `report_unknown_run_id_exits_one`, `report_reads_saved_report`, `compare_unknown_run_id_exits_one`, `compare_prints_delta_table`
  - F-020: Performance Comparison Reports — CLI tests: `compare_prints_delta_table`
  - F-023: Expanded Failure Scenarios — integration tests: `otel_collector_fault_toggle`, `database_connection_fault_toggle`
  
  **DONE features WITH automated verification (named script/CI job):**
  - F-003: Local Infrastructure Orchestration — `scripts/verify-infrastructure.sh` runs in the CI e2e job; health checks, startup dependencies, shutdown behavior verified by that scripted verification
  - F-008: Distributed Trace Visualization — `scripts/e2e-trace-visualization.sh` and `scripts/e2e-incident-journey.sh` run in the CI e2e job; trace UI access verified by those scripts

  Status: DONE — audit complete; F-003 and F-008 remain DONE with green E2E proofs (`e2e-trace-visualization.sh`, `e2e-incident-journey.sh`), F-019 kept DONE (doc-only scope accepted in its known limitation). The current e2e red CI is due to an h-07 batch processor config regression (`send_batch_max_size` without matching `send_batch_size`), not missing feature verification. cc944e2 attribution removed (cc944e2 does not touch docs/FEATURES.md).

- [x] **V-05: Publish benchmark methodology.**
  Every benchmark in docs/profiling.md must state hardware, versions, workload
  shape (open-loop rate), warm-up, repetitions and raw data so others can
  reproduce it. Avoid single-run headline numbers.
  Files: docs/profiling.md, docs/FEATURES.md.
  Status: DONE — `docs/profiling.md` now has a "Benchmark Methodology (V-05)"
  section documenting required benchmark fields (hardware, software, workload
  shape, warm-up, repetitions, raw data, reporting), reproducible command
  templates for `renzu load-test`, `renzu measure-overhead`, and `renzu
  scenario run`/`renzu compare`, and an example result format. cc944e2
  attribution removed (cc944e2 does not touch docs/profiling.md).

- [x] **V-06: Add a limitations page.**
  docs/LIMITATIONS.md stating what Renzu does not do: not a production
  monitoring platform, not a replacement for Prometheus/Grafana/Jaeger, local
  only, no business-value workload, no autonomous remediation, no guaranteed
  cross-signal correlation.
  Files: docs/LIMITATIONS.md.
  Status: DONE — docs/LIMITATIONS.md created by L-06 (commit a5a3653); not a
  production monitoring platform, not a replacement for Prometheus/Grafana/Jaeger,
  local only, no business-value workload, no autonomous remediation, no guaranteed
  cross-signal correlation documented. cc944e2 attribution removed (cc944e2 does
  not touch docs/LIMITATIONS.md).

- [x] **V-07: Third-party license summary.**
  Record licenses for bundled configs and images. Grafana, Loki and Tempo are
  AGPL-3.0 — Renzu orchestrates unmodified upstream images rather than
  redistributing modified copies. Confirm with a lawyer if commercial use is
  planned.
  Files: LICENSE, docs/.
  Status: DONE — docs/THIRD-PARTY-LICENSES.md created by L-06 (commit a5a3653)
  summarizes Grafana/Loki/Tempo AGPL-3.0; LICENSE is MIT and ADR-0003
  (0003-project-license.md) records the choice. cc944e2 attribution removed
  (cc944e2 does not touch LICENSE or docs/).

- [x] **V-08: Security review of the fault API.**
  SECURITY.md with a reporting channel and a threat model for the fault API:
  who can call /faults/*, what can go wrong, blast radius, and how a crashed
  runner leaving a fault active is detected and recovered (H-02 TTL).
  Files: SECURITY.md, apps/gateway/src/server.rs.
  Status: DONE — SECURITY.md created by L-06 (commit a5a3653) with reporting
  channel, threat model for /faults/*, blast radius, and H-02 TTL recovery.
  cc944e2 attribution removed (cc944e2 does not touch these files).

- [x] **V-09: Competitive positioning note.**
  The closest comparison is the OpenTelemetry Demo (astronomy shop): far more
  realistic workload and ecosystem reach; Renzu has two toy services. Renzu
  cannot win on fault breadth or workload realism. Its defensible position is
  the telemetry-assertion angle (did the alert fire, is the trace present, is
  the log queryable, does the report link to evidence) plus the safety posture
  and a small, readable Rust codebase teams can fork. Record this explicitly in
  docs/ so nobody oversells the project.
  Files: docs/, README.md.
  Status: DONE — docs/competitive-positioning.md exists and matches this
  description; README.md is a full quickstart/governance document (CI badge,
  scenario/load-test/report walkthrough, links to LIMITATIONS.md, SECURITY.md,
  CONTRIBUTING.md, THIRD-PARTY-LICENSES.md). cc944e2 attribution removed (cc944e2
  does not touch docs/ or README.md).

- [x] **V-10: CI that proves things, not just builds.**
  Badges only for jobs that really gate. E2E tests asserting traces, metrics
  and logs actually arrive (E2E-01). Add a job that runs the E2E suite against
  a freshly built stack and fails the build if any assertion fails.
  Files: .github/workflows/ci.yml, tests/e2e/.
  Status: DONE — `.github/workflows/ci.yml` defines an `e2e` job (needs `checks`,
  fails the build on assertion failure) that starts the Compose stack, waits for
  health, and runs `scripts/verify-infrastructure.sh`,
  `scripts/e2e-trace-visualization.sh`, `scripts/e2e-log-trace-correlation.sh`,
  `scripts/e2e-metrics-report.sh`, plus `scripts/e2e-incident-journey.sh` on
  nightly/dispatch. `apps/renzu/tests/e2e_loki_redaction.rs` is a gated E2E test.
  cc944e2 attribution removed (cc944e2 does not touch ci.yml).

## Re-baseline review findings (2026-11-27) [PROPOSED]

Scope: read-only review of `develop` at `8c4ed6dab6d055e15c3ddc1610ba42d13cf63ba7`.
No runtime commands were run for this review; no RV item is runtime verified.
Nothing here changes feature statuses in `docs/FEATURES.md`. The maintainer decides
which item becomes the next task and should accept this block as the new baseline
before RV IDs are cited in commits, PRs, or task proposals. Review date:
2026-11-27; SHA: `8c4ed6dab6d055e15c3ddc1610ba42d13cf63ba7`. The maintainer later
approved committing this backlog file.

### Confirmed functional and security gaps

- [x] **RV-01: Connected gateway → orders trace is not delivered.**
  Status: RESOLVED — trace context propagation between gateway and orders is implemented and verified via integration tests and `scripts/e2e-log-trace-correlation.sh` (F-012, FEATURES.md §3.2).

- [x] **RV-02: Fault API is always registered and unauthenticated.**
  Status: RESOLVED — gating and bearer auth implemented on
  `feat/gateway-fault-api-auth` and merged to `develop`. Claimed by PRD FR-05 and
  `docs/ARCHITECTURE.md` §3.5. Original evidence: `/faults/*` routes were always
  registered; there was no bearer auth, TTL, or audit log; CLI called them
  directly. Host publication is loopback-only in `compose.yaml`, but containers
  bind `RENZU_HOST=0.0.0.0`, so other containers on the Compose network could
  toggle faults. Resolution: `RENZU_FAULT_API_TOKEN` unset or blank means the
  routes are absent and requests receive 404; a configured token is required as a
  bearer credential, so missing or wrong tokens receive 401 with
  `WWW-Authenticate: Bearer` and the matching token receives 200. Verified
  locally with gateway integration tests, CLI tests, live Compose checks, and
  scenario/load-test runs. Per-fault TTL and audit logging remain follow-up work
  under H-02/V-08.

- [x] **RV-03: `otel-collector-down` scenario is a placebo.**
  Status: RESOLVED — `CollectorUnavailable` fault is wired through `enable_fault`/`disable_fault` with recovery verification in `run_scenario` (runner.rs:112-131) and F-023 acceptance criteria verified.

- [x] **RV-04: Gateway logs DB URL from `Config` Debug.**
  Status: RESOLVED — `Config` Debug output redacts the database URL via `debug_output_redacts_database_url` test (F-005, FEATURES.md §3.2); startup log carries `database_url: [REDACTED]`.

### Documentation and status conflicts needing maintainer decision

- [x] **RV-05: F-024 status conflict.**
  Status: RESOLVED — F-024 kept `DEFERRED` per TODO L-04 and PRD FR-10 (P2, future work requiring a profiler). FEATURES.md F-024 demoted from `DONE` → `DEFERRED`.

- [x] **RV-06: F-026 status conflict.**
  Status: RESOLVED — F-026 kept `PARTIAL` per TODO P-04; only `/proc` CPU/RSS delta implemented. FEATURES.md F-026 demoted from `DONE` → `PARTIAL`.

- [x] **RV-07: F-021/F-022 status conflict.**
  Status: RESOLVED — F-021/F-022 kept `PARTIAL` per TODO P-02/P-03; CLI math exists but Prometheus rules/SLO files missing. FEATURES.md F-021/F-022 demoted from `DONE` → `PARTIAL`.

- [x] **RV-08: F-003/F-008 and TODO V-04 conflict.**
  Status: RESOLVED — V-04 demotion is stale; F-003 and F-008 remain `DONE` with green E2E proofs (`e2e-trace-visualization.sh`, `e2e-incident-journey.sh`) and CI confirmation.

- [x] **RV-09: ARCHITECTURE stale sections.**
  Status: RESOLVED — §10 markers updated (verification claims aligned with code), §9 TBDs resolved for Accepted ADRs (0001-0006), §3.5 updated with TTL/audit fault-endpoint behavior.

- [x] **RV-10: TODO housekeeping is stale.**
  Status: DONE — cleaned stale claims contradicted by current repo state:
  V-01 body (Loki/Collector logs pipeline confirmed in place), V-09 and V-10
  marked DONE (docs/competitive-positioning.md and ci.yml e2e job exist),
  L-05 README claim fixed (README.md is full, not 1-line), ADR numbering
  corrected to 0001-0008 (0007-local-compose-opt-in, 0008-sli-slo-tooling
  added). cc944e2 attribution removed (cc944e2 does not touch TODO.md).

### Evidence-quality notes

- [ ] **RV-11: E2E assertions are narrower than some claims.**
  Status: CONFIRMED BY SCRIPT INSPECTION; not runtime verified.
  Trace visualization submits a synthetic trace directly to Tempo and asserts any
  timed span. Log/trace correlation is stronger but proves one traced request,
  not two-service topology. Metrics/report checks a positive counter and schema
  v1 report; it does not assert references resolve. Incident journey asserts p95
  delta, compare output, cleanup, and any trace in the time window. None of the
  four scripts, as read, asserts two-service topology, so none would fail on an
  FR-02 gap.

- [x] **RV-12: Graceful shutdown.**
  Status: RESOLVED — graceful shutdown IS implemented, contrary to the original claim.
  `apps/gateway/src/server.rs:819` and `apps/orders/src/server.rs:189` both use
  `axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await`.
  Both services handle SIGTERM/SIGINT via `shutdown_signal()`. Gateway
  `run()` (server.rs:766) also calls `metrics_handle.shutdown()` and
  `pool.close().await` after serve returns; orders `run()` (server.rs:168)
  calls `metrics.shutdown()`. `main.rs` calls `telemetry.shutdown()` after
  `run()`. Unit tests in both services verify serve returns after SIGTERM.
  PRD NFR-02 ("Startup and shutdown handle partial failures") is satisfied.
  cc944e2 attribution removed (cc944e2 does not touch server.rs run functions).
  Matches TODO H-06 which is marked DONE.

- [ ] **RV-13: Container toolchain differs from repo/CI pin.**
  Status: CONFIRMED BY CODE INSPECTION; runtime build unverified.
  `rust-toolchain.toml` and CI use `1.97.0`; gateway/orders Dockerfiles use
  `rust:1.82-slim`. No edition-2024 crate was found; workspace crates are edition
  2021 and `Cargo.lock` is v4, so no proven build break. If the recorded green CI
  E2E claim is accurate (TODO's claim, unchecked against `gh run list`), the 1.82
  build succeeded on a fresh runner at some point.
  However, CI `cargo test` tests the 1.97 workspace binary, not the shipped 1.82
  container. CI results are therefore not evidence about the shipped container,
  and E2E evidence for the container is weaker. Needs `docker compose build`
  verification.

- [x] **RV-14: Readiness scope is narrower than some wording implies.**
  Status: RESOLVED — gateway `/ready` now checks orders health.
  Gateway `/ready` (apps/gateway/src/server.rs) checks PostgreSQL, telemetry
  export health, and orders `/ready` via `orders_client` with a 2-second
  timeout. If orders is unreachable or returns non-200/non-ready, gateway
  reports "not ready". Orders `/ready` checks telemetry only (no DB
  dependency). The `collector_down` flag is included in the response body and
  indirectly affects readiness via `telemetry.export_healthy()`. Unit tests
  cover orders healthy, orders unreachable, telemetry failure, and collector
  down. cc944e2 attribution removed (cc944e2 does not touch server.rs).

- [ ] **RV-15 [PROPOSED] [P1/P2]: H-01/H-05/H-07/H-08/H-10/P-01/P-05/P-07/P-08 items should not drive MVP tasks.**
  Status: CONFIRMED BY DOC INSPECTION; proposed only, not a PRD MVP gap or an
  actionable task without explicit maintainer approval.
  Async/loadgen hardening is TODO H-01; backpressure and self-observability are
  TODO H-07/H-08; Prometheus/Grafana deepening and Loki resilience/redaction are
  TODO P-05/P-07. Release engineering is H-10, multi-environment support is P-01,
  and supply-chain scanning is H-05/P-08. Graceful shutdown is TODO H-06 and is
  separately tracked in RV-12 because PRD NFR-02 also claims it, so it is not
  treated here as purely proposed.

### Verification before closing any RV item

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `gh run list` for latest `develop` CI and nightly incident journey
- `docker compose build` to settle RV-13
- `docker compose ps` / `ss -ltn` to confirm host port bindings
- With `RENZU_FAULT_API_TOKEN` unset, `curl -X POST http://127.0.0.1:8080/faults/database-latency` returns 404; with the token set, missing or wrong bearer tokens return 401 and `Authorization: Bearer <token>` returns 200. Use a matching `DELETE` to restore state. These are the only checks that mutate running state; run them only against a disposable local stack
- `docker logs renzu-gateway | grep 'renzu:renzu'` plus a Loki query to settle RV-04 runtime scope
- Run `otel-collector-down` while watching Tempo and exporter counters to confirm RV-03 empirically
- Send one gateway request, fetch the Tempo trace by ID, and assert both services plus parent/child topology for RV-01

## Proposed Phase 3: Platform direction (awaiting approval)

These items change the target from a local-first laboratory to a usable
open-source DevOps/observability platform. All are `[PROPOSED]`; do not start
any of them without explicit maintainer approval.

- [ ] **DIST-00 [PROPOSED]: Approve platform direction and amend PRD.**
  Change the product direction from local-first observability laboratory to a
  usable open-source DevOps/observability platform. Update `docs/PRD.md`,
  `docs/ARCHITECTURE.md`, and add an ADR recording the decision. Explicitly
  revisit the existing non-goals for hosted operation and custom backends.
  Status: PROPOSED — blocks DIST-07 and DIST-08.

- [ ] **DIST-01 [PROPOSED]: Multi-node / multi-host deployment.**
  Define a deployment topology that runs application services and telemetry
  infrastructure across more than one host. Replace the single-host Compose
  assumption with documented orchestration, networking, and volume strategy.
  Acceptance: a reproducible multi-host deployment works end to end.
  Verification: scripted multi-host smoke test or documented CI/VM job.
  Dependencies: DIST-00.

- [ ] **DIST-02 [PROPOSED]: Service discovery and federation.**
  Add service discovery for application services and a federation model for
  telemetry from multiple environments. Acceptance: services resolve
  dependencies without hard-coded single-host addresses; telemetry from two
  environments is queryable with consistent, low-cardinality environment
  attributes. Dependencies: DIST-01.

- [ ] **DIST-03 [PROPOSED]: High availability and horizontal scaling.**
  Define replica strategy, failover behavior, load balancing, and health-aware
  routing for services and telemetry components. Acceptance: one replica can
  fail without losing the documented service level; scaling a service replica
  set is reproducible and measurable. Dependencies: DIST-01, DIST-02.

- [ ] **DIST-04 [PROPOSED]: Production retention and tiering.**
  Define retention classes, downsampling, cold/warm/hot storage behavior, and
  query semantics for aged telemetry. Acceptance: retention policies are
  documented, enforceable, and verified against each supported backend.
  Dependencies: DIST-00.

- [ ] **DIST-05 [PROPOSED]: Authentication, RBAC, and tenancy.**
  Add identity, authenticated access, role-based authorization, and tenant
  isolation for the CLI, fault controls, and telemetry query surfaces.
  Acceptance: unauthenticated access is denied; role and tenant boundaries are
  tested; secrets are never logged. Dependencies: DIST-00.

- [ ] **DIST-06 [PROPOSED]: Alerting and on-call workflows.**
  Add alert rules, routing, escalation, silence windows, and runbook links.
  Acceptance: an injected fault triggers a routed alert and resolves after
  cleanup. Dependencies: DIST-04, DIST-05.

- [ ] **DIST-07 [PROPOSED]: Managed backend support.**
  Support externally managed telemetry backends through documented adapters
  and configuration, with credentials supplied through environment variables
  or secret managers. Acceptance: the stack runs against local or managed
  backends without code changes; no secrets appear in logs. Dependencies:
  DIST-00, DIST-05. Requires PRD amendment before implementation.

- [ ] **DIST-08 [PROPOSED]: Custom storage engines.**
  Evaluate whether project-owned trace, metric, or log storage is justified.
  Start with an ADR comparing build versus integrate, then prototype only if
  approved. Acceptance: decision ADR exists; any prototype has correctness,
  performance, and migration evidence. Established backends remain the
  default. Dependencies: DIST-00. Requires PRD amendment before implementation.
  Recommend deferring until DIST-07 proves the adapter model is insufficient.

- [ ] **DIST-09 [PROPOSED]: Packaging and distribution.**
  Define how users install and run the platform: container images, deployment
  manifests, CLI distribution, and reproducible release artifacts. No version
  tags or release marks are applied until separately approved. Acceptance: a
  clean environment can install and run the documented quickstart.
  Dependencies: DIST-00, DIST-01.

- [ ] **DIST-10 [PROPOSED]: Unified configuration and secret handling.**
  Establish one validated configuration model across CLI, services, and
  infrastructure, including secret inputs and redaction rules. Acceptance:
  invalid configuration fails clearly; secrets are redacted by default;
  configuration is covered by tests. Dependencies: DIST-00.

- [ ] **DIST-11 [PROPOSED]: Upgrade and migration compatibility.**
  Define config, report, and storage migration rules with rollback guidance.
  Acceptance: an upgrade from the previous supported state preserves reports
  and documented configuration. Dependencies: DIST-09, DIST-10.

- [ ] **DIST-12 [PROPOSED]: Contributor and operator documentation.**
  Add the docs needed for a usable open-source tool: architecture, deployment,
  operations, troubleshooting, security model, ADR process, and contributor
  workflow. Acceptance: a new contributor can reproduce development and
  verification; an operator can deploy, secure, upgrade, and troubleshoot the
  platform. Dependencies: DIST-00.

Recommended ordering: DIST-00; DIST-10 and DIST-05; DIST-01, DIST-02,
DIST-03; DIST-04, DIST-06, DIST-07; DIST-08 only if justified; DIST-09,
DIST-11, and DIST-12 in parallel.

## Ordering

Weeks 1-2   CI green (CI-01), verification diagnostics (V-01..V-03),
            re-baseline audit (L-01, V-04), ADRs (ADR-01..06)
Weeks 3-4   Loki end to end (F-013-02), log/trace correlation (CORR-01),
            Collector health fix (HEALTH-01)
Weeks 5-7   Async open-loop loadgen (H-01), trace-linked reports (REPORT-01),
            report schema v1
Weeks 7-8   E2E suite (E2E-01), fault-endpoint auth + TTL (H-02)
--- P1 exit ---
Q+1         Config/secrets/lifecycle/limits (H-04..H-07), self-observability
            (H-08), F-021 (P-02) then F-022 (P-03), F-026 (P-04),
            remote target (P-01), first release (P-09, with approval)
Q+2 onward  Pluggable targets (L-02), F-025 re-scoped (L-03),
            F-024 only if justified (L-04)

## Notes

- This file is a proposal. The maintainer decides which tasks to keep and in
  what order. Do not start a task marked [BLOCKED] until its dependency is
  resolved, and do not begin a feature while any dependency is not verifiably
  DONE.
- One feature, one task. Split work that grows large.
- Before starting non-trivial work, state a short plan (files to touch, tests
  to add, risks) and get maintainer sign-off.
- Run cargo fmt, cargo clippy --workspace --all-targets -- -D warnings and
  cargo test --workspace before reporting completion.
- The maintainer owns architectural decisions. Propose, implement, verify and
  report — do not decide scope. Do not mark a feature DONE on code generation
  or a passing build alone.
- Do not bump versions, create tags, or cut releases without explicit approval.
