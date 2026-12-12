# TODO

Maintainer-owned backlog. One task at a time. Do not mark a feature DONE on a passing build alone; record real verification.

## Current reality (2026-12-12)

- Lab MVP scope is implemented on `develop` (`2cdcce1`): two Rust/Axum services, the `renzu` CLI, a pinned local Compose observability stack, scenarios/load/compare/diagnose/report, and E2E proof scripts.
- `v0.0.0` tag exists on `origin` (`c8d29d3`, merge of `develop` into `main`).
- Local workspace checks pass: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` (known Cargo manifest warning only), `cargo test --workspace` (201 passed).
- CI is not green right now. Latest `develop` run (`48064024585`) failed: `e2e` could not start `renzu-otel-collector` on pinned `otel/opentelemetry-collector-contrib:0.113.0` (`no storage client extension found` for the Loki exporter sending-queue/file-storage wiring). `trivy`, `gitleaks`, and `cargo-deny` also failed due workflow/tooling issues. `checks` and `config-validate` passed.
- Direction (proposed): **A. portable local observability lab kit** -> **B. CI observability test harness**. Platform/multi-host work stays deferred until A/B prove useful.

## Now - Phase 0: make the ground truth green (blocking)

- [ ] **P0-01: Fix collector config for the pinned otelcol-contrib image.**
  Reproduce locally with `docker compose -f compose.yaml -f compose.local.yaml up -d`. Fix `deploy/otel-collector/config.yaml` so the collector starts cleanly on `otel/opentelemetry-collector-contrib:0.113.0` (sending queue / file_storage wiring). Verify `docker compose -f compose.yaml -f compose.local.yaml config --quiet` and a healthy collector.
  Acceptance: collector becomes healthy; `./scripts/verify-infrastructure.sh`, `./scripts/e2e-trace-visualization.sh`, `./scripts/e2e-log-trace-correlation.sh`, `./scripts/e2e-metrics-report.sh` pass against a fresh stack.

- [ ] **P0-02: Fix CI supply-chain/security jobs.**
  Repair or pin the Trivy action reference, gitleaks workflow/config, and cargo-deny setup so failures reflect real findings, not broken workflow wiring. Fold in collector-config validation (G-04) so invalid `deploy/otel-collector/config.yaml` fails before e2e.
  Acceptance: `checks`, `config-validate`, `e2e`, `trivy`, `gitleaks`, and `cargo-deny` run meaningfully on `develop`.

- [ ] **P0-03: Reconcile status docs with real CI.**
  After P0-01/P0-02 land, update stale "CI green / green on develop" claims. Refresh CI notes, relevant `docs/FEATURES.md` verification evidence, and README only where claims are no longer true.
  Acceptance: no doc claims green CI unless the referenced run is green.

- [x] **P0-04: Record the P-09 release note.**
  Status recorded: `v0.0.0` tag exists on `origin` (`c8d29d3`). Do not create/publish new releases without explicit maintainer approval.

- [ ] **P0-05: Prove green CI on `develop`.**
  After P0-01/P0-02, record the green run IDs for `checks`, `config-validate`, `e2e`, `trivy`, `gitleaks`, and `cargo-deny`. Fix any remaining non-doc blocker before claiming green.
  Acceptance: one referenced `develop` run is fully green.

- [ ] **P0-06: Align container toolchain with workspace/CI (RV-13).**
  Make service Dockerfiles use the pinned toolchain strategy (`rust-toolchain.toml` / same supported Rust version as CI) and verify `docker compose build` plus e2e against built images.
  Acceptance: built containers and CI test the same supported Rust toolchain.

- [ ] **P0-07: CI failure artifacts.**
  On e2e failure upload `docker compose ps`, compose logs, script output, and generated report JSON as workflow artifacts.
  Acceptance: a failed run is diagnosable from CI artifacts without rerunning locally.

- [ ] **P0-08: Local CI mirror.**
  Confirm `scripts/ci-local.sh` (or equivalent documented command) mirrors the meaningful local CI checks, including collector-config validation (G-04). Document the single command in README/CONTRIBUTING.
  Acceptance: one command covers fmt/clippy/test/config validation/e2e where practical; docs point to it.

- [ ] **P0-09: Workflow action pinning audit.**
  Pin/verify GitHub Actions refs consistently (version/SHA policy) and document the rule.
  Acceptance: no unresolved or adrift action refs; policy recorded.

## Next - Phase 1: v0.1 portable observability lab kit (proposed)

Goal: a trustworthy, installable local lab a developer can run from a clean checkout to reproduce and inspect an incident.

- [ ] **A-01: Define v0.1 scope (ADR/PRD delta). [PROPOSED]**
  Declare the product as a portable local observability lab kit (not a production platform). State supported workflow, supported environment, and explicit non-goals.
  Files: `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/decisions/`.

- [ ] **A-02: Add `renzu verify` proof command. [PROPOSED]**
  Add a CLI command that runs core proofs (stack health, trace reachability, log/trace correlation, metrics/report sanity) and exits non-zero on failure with actionable diagnostics.
  Acceptance: replaces manual "run these 4 scripts" as the happy path; covered by tests.

- [ ] **A-03: One-command quickstart. [PROPOSED]**
  Make `renzu up` (or equivalent documented flow) bring up the stack, wait for readiness, and print next actions/URLs. Works with documented dependencies only.
  Acceptance: clean-machine quickstart documented and smoke-tested.

- [ ] **A-04: Stabilize CLI/report contract. [PROPOSED]**
  Versioned report schema, documented exit codes, stable JSON/text output for `report`/`compare`/`diagnose`/`verify`.
  Acceptance: schema/tests guard compatibility; docs updated.

- [ ] **A-05: Release artifacts (maintainer-approved). [PROPOSED]**
  Reproducible CLI binaries plus checksums; container image publish workflow; release notes/checklist. No version bump/tag beyond explicit approval.
  Acceptance: a clean machine can install/run the documented quickstart from released artifacts.

- [ ] **A-06: Docs for the real user path. [PROPOSED]**
  5-minute quickstart, "investigate an incident", troubleshooting, and "what this is / is not".
  Files: `README.md`, `docs/runbooks/`.

- [ ] **A-07: Configuration contract cleanup. [PROPOSED]**
  Make `renzu config` the single documented source of truth; validate inputs; keep secrets redacted; document precedence.

- [ ] **A-08: `renzu doctor` preflight. [PROPOSED]**
  Check Docker/Compose availability, required ports, config validity, and writable reports dir; print actionable fixes.
  Acceptance: command exits non-zero with clear diagnostics when prerequisites fail.

- [ ] **A-09: One known-good demo path. [PROPOSED]**
  A single documented command flow that produces a deterministic "incident -> evidence -> report" walkthrough (baseline + fault + compare/diagnose/report).
  Acceptance: clean checkout can follow it without reading source.

- [ ] **A-10: Failure UX polish. [PROPOSED]**
  Clear errors for missing stack, unhealthy dependency, unreachable OTLP/Tempo/Prometheus/Loki, port conflicts, and invalid config.
  Acceptance: key failure paths return actionable messages and stable exit codes.

- [ ] **A-11: Install/run packaging. [PROPOSED]**
  Document supported install paths (`cargo install --path ...` / release binary) and verify the quickstart from a clean machine.
  Acceptance: install plus quickstart steps are reproducible; no hidden local assumptions.

- [ ] **A-12: Observability contract doc. [PROPOSED]**
  Document emitted signals (metric/span/log names, key attributes/labels), correlation guarantees, and known limits.
  Files: `docs/` plus README link.
  Acceptance: a user can tell what to query and what is/not guaranteed.

- [ ] **A-13: Release readiness checklist (maintainer-approved). [PROPOSED]**
  Changelog template, release checklist, artifact/checksum verification steps, and rollback notes. No version/tag bump without approval.
  Acceptance: a maintainer can cut the next approved release without ad-hoc steps.

- [ ] **A-14: `renzu version` / `--version`. [PROPOSED]**
  Print CLI version, build metadata (when available), and report/config schema version.
  Acceptance: stable output; tested.

- [ ] **A-15: `renzu doctor` prerequisite detail. [PROPOSED]**
  Extend A-08 with Docker/Compose versions, port collisions, missing `.env`/config keys, and writable `reports/` checks.
  Acceptance: each failure includes a concrete fix.

- [ ] **A-16: `renzu init`. [PROPOSED]**
  Generate `.env`/config skeleton safely (no overwrite unless `--force`), with local-only defaults and secret-handling guidance.
  Acceptance: idempotent; never prints secrets; tests cover existing-file behavior.

- [ ] **A-17: `renzu reset` / cleanup. [PROPOSED]**
  Safe teardown plus explicit flags for volume/report cleanup (destructive actions opt-in).
  Acceptance: no data loss by default; clear warnings and docs.

- [ ] **A-18: Report lifecycle. [PROPOSED]**
  `renzu report list` (and optional prune/filter by age/scenario) with stable run metadata.
  Acceptance: users can locate/clean runs without manual file spelunking.

- [ ] **A-19: Machine-readable output. [PROPOSED]**
  `--output json|text` for `status`, `report`, `compare`, `diagnose`, `verify`, and `doctor`.
  Acceptance: documented schema/exit codes; snapshot tests.

- [ ] **A-20: `renzu smoke`. [PROPOSED]**
  Fast confidence check (stack ready plus one traced request plus one metric/log proof).
  Acceptance: faster than full verify; clear pass/fail.

- [ ] **A-21: Shell completions. [PROPOSED]**
  Generate bash/zsh/fish completions.
  Acceptance: documented install; smoke-tested.

- [ ] **A-22: Scenario catalog doc. [PROPOSED]**
  For each built-in scenario: purpose, trigger, expected signals, blast radius, cleanup, and verification query.
  Files: `docs/scenarios/` or runbook.

- [ ] **A-23: Scenario validation. [PROPOSED]**
  Validate scenario inputs/definitions before run; reject unknown/unsafe values with actionable errors.
  Acceptance: fails fast; no arbitrary shell execution.

- [ ] **A-24: Known-good demo script. [PROPOSED]**
  One command/scripted flow: baseline -> fault -> compare -> diagnose -> report, with expected output markers.
  Acceptance: clean checkout can follow without reading source.

- [ ] **A-25: Troubleshooting runbook. [PROPOSED]**
  Symptom -> check -> fix (ports, missing env, collector down, no traces, Loki labels, stale volumes, permission issues).
  Files: `docs/runbooks/troubleshooting.md`.

- [ ] **A-26: Observability contract. [PROPOSED]**
  Publish metric/span/log names, required attributes/labels, correlation fields, and what is not guaranteed.
  Acceptance: docs match tests.

- [ ] **A-27: Signal contract tests. [PROPOSED]**
  Tests guarding required telemetry names/attributes/correlation fields.
  Acceptance: breaking signal changes fail CI.

- [ ] **A-28: CLI UX golden tests. [PROPOSED]**
  Snapshot/golden tests for help, key errors, and report/compare text output.
  Acceptance: UX regressions are visible.

- [ ] **A-29: Sample report fixtures. [PROPOSED]**
  Checked-in anonymized sample report JSON used by docs/tests.
  Acceptance: schema/examples stay in sync.

- [ ] **A-30: Exit-code/error catalog. [PROPOSED]**
  Document exit codes/error categories for scripting (`ok`, `assertion failed`, `env unavailable`, `invalid config`, etc.).
  Acceptance: docs plus tests.

- [ ] **A-31: Support/install matrix. [PROPOSED]**
  Supported OS/arch, Docker/Compose minimums, Rust/toolchain expectations, install paths.
  Acceptance: quickstart states what is supported vs best-effort.

## Security / fault-API hardening (proposed)

- [ ] **S-01: Fault API security audit. [PROPOSED]**
  Verify/document defaults: loopback-only bind, fault endpoints disabled when token unset, bearer token required when enabled, no secrets in logs/reports, TTL bounds enforced (1-3600), bounded request bodies.
  Files: `SECURITY.md`, `docs/runbooks/`, gateway fault handlers/tests.
  Acceptance: tests cover unauthenticated/invalid/expired-token paths and disabled-mode behavior.

- [ ] **S-02: Fault audit log contract. [PROPOSED]**
  Structured audit events for enable/disable/expire/reject with action, fault, ttl, outcome, timestamp, request id (no token/payload secrets).
  Acceptance: schema documented; tests assert fields and redaction.

- [ ] **S-03: Fault control UX. [PROPOSED]**
  `renzu fault status` / `renzu fault clear` (name TBD) showing active faults and expiry; clear requires explicit confirmation/flag.
  Acceptance: CLI output is machine-readable; no silent global clear.

- [ ] **S-04: Fault injection safety limits. [PROPOSED]**
  Enforce allowlisted fault names/params, max concurrent active faults (or explicit rule), max TTL, and idempotent enable/disable semantics.
  Acceptance: invalid/unsafe inputs fail with actionable errors; tests cover bounds.

- [ ] **S-05: Endpoint/input hardening. [PROPOSED]**
  Validate configured backend URLs/schemes for CLI/report/verify paths; reject unsafe/unsupported targets with clear errors. Keep SSRF-prone fetches constrained to configured local/backends.
  Acceptance: tests for bad scheme/host/port/config; no secret leakage in errors.

- [ ] **S-06: Secret-handling guardrails. [PROPOSED]**
  Redaction tests for tokens/passwords/DB URLs in CLI output, logs, reports, and CI artifacts. Ensure `.env.example` stays local-only and non-secret.
  Acceptance: automated test/scan catches known secret patterns in generated outputs.

- [ ] **S-07: Dependency/container vuln triage policy. [PROPOSED]**
  Define how gitleaks/cargo-deny/trivy findings are triaged (block/allowlist-with-expiry/owner). Document exception format.
  Files: `SECURITY.md`, `CONTRIBUTING.md`, CI config.
  Acceptance: policy documented; no silent ignores.

- [ ] **S-08: `renzu doctor` security checks. [PROPOSED]**
  Extend A-08/A-15 with warnings for risky local config: missing fault token when fault workflows requested, published non-loopback bind in overrides, world-readable `.env`, missing/weak local-only defaults.
  Acceptance: warnings include fixes; never prints secret values.

## Telemetry / schema versioning (proposed)

- [ ] **T-01: Versioned output contract. [PROPOSED]**
  Add explicit `schema_version` (and `tool_version`) to report JSON and all machine-readable CLI outputs (`status/report/compare/diagnose/verify/doctor`).
  Acceptance: documented; snapshot tests.

- [ ] **T-02: Report schema migration policy. [PROPOSED]**
  Define compatibility rules (backward read, forward reject with clear error, migration notes). Support reading previous schema versions when feasible.
  Acceptance: fixtures for old/new schemas; migration tests.

- [ ] **T-03: Golden schema fixtures. [PROPOSED]**
  Checked-in anonymized report/CLI JSON fixtures per schema version.
  Acceptance: CI detects accidental schema drift.

- [ ] **T-04: Telemetry signal versioning. [PROPOSED]**
  Versioned catalog for metric/span/log names and required attributes; deprecation/rename policy.
  Files: `docs/telemetry-contract.md` (name TBD).
  Acceptance: catalog maps to code/tests.

- [ ] **T-05: Signal compatibility tests. [PROPOSED]**
  Tests assert required metric names/labels, span names/attributes, log correlation fields, and report references.
  Acceptance: breaking signal change fails before merge.

- [ ] **T-06: CLI exit-code contract. [PROPOSED]**
  Stable exit codes for success/assertion-fail/env-unavailable/invalid-config/internal error; JSON error object shape.
  Acceptance: documented and tested.

- [ ] **T-07: Config schema versioning. [PROPOSED]**
  Versioned config format (or explicit unversioned-v1 rule), unknown-field behavior documented, migration path for config changes.
  Acceptance: invalid/old config errors are actionable.

## Performance / load realism (proposed)

- [ ] **L-01: Load model spec. [PROPOSED]**
  Document semantics: open vs closed loop, rate accuracy, warmup/cooldown, duration, concurrency, coordinate omission, clock source, environment capture.
  Files: `docs/perf-methodology.md`.
  Acceptance: methodology reproducible from docs.

- [ ] **L-02: Workload profiles. [PROPOSED]**
  Add named profiles: steady, ramp, spike, burst, soak-short (bounded) with declared parameters.
  Acceptance: CLI accepts profiles; report records profile and actual achieved rate.

- [ ] **L-03: Load-generator truthfulness. [PROPOSED]**
  Report scheduled vs achieved RPS, dropped/overdue requests, client-side saturation, and measurement caveats.
  Acceptance: report distinguishes target pressure from service latency.

- [ ] **L-04: Realistic failure mixes. [PROPOSED]**
  Scenarios/profiles combining latency plus error rate plus partial dependency failure (where supported) with clear expected signals.
  Acceptance: each has documented expected telemetry and cleanup.

- [ ] **L-05: Resource/overhead evidence. [PROPOSED]**
  Capture CPU/mem/net/container stats during runs (best-effort) and include in report/compare.
  Acceptance: overhead claims are backed by recorded data.

- [ ] **L-06: Baseline reference run. [PROPOSED]**
  Checked-in reference benchmark artifact (environment metadata plus raw report) for the supported local baseline.
  Acceptance: reproducible within documented tolerance; not presented as universal.

- [ ] **L-07: Regression threshold checks. [PROPOSED]**
  Optional `renzu compare --threshold ...` / assertion rule for p95/error/throughput deltas.
  Acceptance: deterministic exit code and delta output.

- [ ] **L-08: Capacity limits doc. [PROPOSED]**
  Document what the lab can/can't simulate (local single-host, no prod traffic-shape claims, resource caps).
  Acceptance: README/LIMITATIONS aligned.

## Demo packaging (proposed)

- [ ] **D-01: One-command demo. [PROPOSED]**
  `renzu demo` (or scripted equivalent) runs: preflight -> up -> baseline -> fault -> compare -> diagnose -> report -> cleanup prompt.
  Acceptance: clean checkout completes with expected evidence markers.

- [ ] **D-02: Demo transcript. [PROPOSED]**
  Copy-paste terminal transcript with expected key output (run IDs redacted/normalized). No binary screenshots required.
  Files: `docs/demo.md`.
  Acceptance: matches current CLI output.

- [ ] **D-03: Sample evidence bundle. [PROPOSED]**
  Checked-in anonymized sample report JSON plus short "how to read this report" note.
  Files: `docs/examples/`.
  Acceptance: used by docs and schema tests.

- [ ] **D-04: Query cookbook. [PROPOSED]**
  Ready-to-run Prometheus/Loki/Tempo/Grafana queries for the demo incident (trace lookup, correlated logs, latency/error metrics).
  Files: `docs/runbooks/queries.md`.
  Acceptance: queries match emitted signal contract.

- [ ] **D-05: Demo reset/cleanup. [PROPOSED]**
  Safe reset command/section that returns to a known-good state after a failed demo.
  Acceptance: documented; non-destructive by default.

- [ ] **D-06: README "show me in 5 minutes". [PROPOSED]**
  Tight top section: install, one demo command, where to see evidence, what success looks like.
  Acceptance: no source reading needed.

- [ ] **D-07: Release demo artifact check. [PROPOSED]**
  For approved releases, smoke-test the packaged artifact by running `--version`, `doctor`, and the demo/smoke path.
  Acceptance: release checklist includes this gate.


## Ops / diagnostics (proposed)

- [ ] **O-01: `renzu support-bundle`. [PROPOSED]**
  Collect redacted diagnostics for bug reports: CLI/version, OS/arch, Docker/Compose versions, config summary (redacted), `compose ps`, selected service logs, health endpoint results, last report pointer.
  Acceptance: no secrets/tokens/DB URLs in bundle; safe to attach to an issue.

- [ ] **O-02: `renzu logs [service]`. [PROPOSED]**
  Thin wrapper over compose logs with service validation and actionable errors when stack is missing.
  Acceptance: clear failure when compose/env unavailable.

- [ ] **O-03: `renzu open` / URL summary. [PROPOSED]**
  Print (optionally open) Grafana/Tempo/Prometheus/Loki URLs from resolved config.
  Acceptance: uses config source of truth; no browser dependency required.

- [ ] **O-04: `renzu status --verbose`. [PROPOSED]**
  Endpoint-level health/readiness/exporter status for gateway, orders, collector, Tempo, Loki, Prometheus, Grafana.
  Acceptance: distinguishes "not running", "unhealthy", "unreachable".

- [ ] **O-05: CLI debug mode. [PROPOSED]**
  `--debug` / `RENZU_LOG=debug` structured diagnostics to stderr; never logs secrets.

## Reproducibility / provenance (proposed)

- [ ] **R-01: Environment fingerprint in reports. [PROPOSED]**
  Record tool/schema version, OS/arch, Docker/Compose versions, image tags (digests when available), config hash (redacted), and git SHA when present.
  Acceptance: report makes a run reproducible/auditable.

- [ ] **R-02: Image digest pin/update flow. [PROPOSED]**
  Decide tag-only vs tag+digest policy; document how pinned images are bumped/verified.
  Files: `compose.yaml`, `docs/decisions/`, CONTRIBUTING.
  Acceptance: update process is explicit and tested.

- [ ] **R-03: Deterministic demo/run metadata. [PROPOSED]**
  Where randomness exists (IDs/timing), record it; keep demo path stable/normalized for docs.

## Observability stack quality (proposed)

- [ ] **G-01: Prometheus rule tests. [PROPOSED]**
  `promtool test rules` for recording/alert rules in CI.
  Acceptance: rule regressions fail CI.

- [ ] **G-02: Dashboard provisioning smoke test. [PROPOSED]**
  Verify Grafana dashboards/datasources provision cleanly (UIDs resolve, JSON valid).
  Acceptance: broken provisioning fails CI.

- [ ] **G-03: Alertmanager config smoke test. [PROPOSED]**
  Validate Alertmanager config and document a safe test-alert path.

- [ ] **G-04: Collector config validation in CI. [PROPOSED]**
  Validate `deploy/otel-collector/config.yaml` against the pinned collector image during CI (prevents the P0-01 class of failure).
  Acceptance: invalid collector config fails before e2e.

- [ ] **G-05: Low-resource profile. [PROPOSED]**
  Document/optionally provide a reduced-resource local profile with explicit tradeoffs.

## Educational / lab content (proposed)

- [ ] **E-01: Incident lab index. [PROPOSED]**
  Index scenarios/experiments by symptom, learning objective, signals, and expected evidence.

- [ ] **E-02: Guided experiments pack. [PROPOSED]**
  Add walkthroughs for existing scenarios (collector down, DB latency, downstream timeout, error burst): symptom -> hypothesis -> query -> confirmation.
  Files: `docs/experiments/`.

- [ ] **E-03: "How to read the signals" doc. [PROPOSED]**
  Short guide: trace/span, correlated log, metric, report fields; linked from demo.

- [ ] **E-04: Glossary. [PROPOSED]**
  SLI/SLO/trace/span/cardinality/OTLP/collector terms used by Renzu docs.

## Maintainer / repo hygiene (proposed)

- [ ] **X-01: Task aliases. [PROPOSED]**
  `make`/just/script aliases for fmt/clippy/test/e2e/demo that mirror CI commands.

- [ ] **X-02: Issue/PR templates. [PROPOSED]**
  Bug template asks for `renzu support-bundle`/versions/repro; PR template includes verification checklist.

- [ ] **X-03: ADR index. [PROPOSED]**
  `docs/decisions/README.md` table (status/date/summary) for 0001+.

- [ ] **X-04: Changelog discipline. [PROPOSED]**
  Keep a simple `CHANGELOG.md` (Unreleased) once post-v0.0.0 changes start.

- [ ] **X-05: Docs link/command drift check. [PROPOSED]**
  CI check for stale commands/links in README/runbooks (overlaps Q-04; implement once).


## CLI contract polish (proposed)

- [ ] **P-01: Global flag/output contract. [PROPOSED]**
  Consistent `--output json|text`, `--quiet`, `--no-color`, `--debug`, `--config`, and `--timeout` across commands; TTY-aware color.
  Acceptance: behavior documented and covered by CLI tests. (Extends A-19/T-01.)

- [ ] **P-02: Config precedence spec. [PROPOSED]**
  Define and test precedence: flags > env > config file > defaults.
  Acceptance: precedence documented; tests cover overrides and conflicts. (Extends A-07/T-07.)

- [ ] **P-03: `--dry-run` for mutating commands. [PROPOSED]**
  `up/down/reset/demo/fault clear` (names TBD) print resolved actions with no side effects.
  Acceptance: no state changes in dry-run mode; output is machine-readable.

- [ ] **P-04: Signal/cancel handling. [PROPOSED]**
  Ctrl-C cancels waits/polls cleanly; child operations are cleaned up where safe; no partial "success" report.
  Acceptance: interrupt paths return stable exit code/message and leave no misleading artifacts.

- [ ] **P-05: Help/examples UX. [PROPOSED]**
  Stable `--help`/`help <command>` synopsis and examples for core workflows.
  Acceptance: golden tests cover key help output. (Extends A-28.)

## State / migration / compatibility (proposed)

- [ ] **M-01: State compatibility marker. [PROPOSED]**
  Detect old report/config/compose-volume incompatibility and return an actionable reset/migrate message.
  Acceptance: incompatible state fails clearly; no silent corruption.

- [ ] **M-02: Migration path. [PROPOSED]**
  Provide `renzu migrate` or a documented migration/reset flow for report/config schema changes.
  Acceptance: migration or reset path is explicit and tested. (Ties T-02/T-07.)

- [ ] **M-03: Backend/image compatibility matrix. [PROPOSED]**
  Record supported/tested versions for otelcol/Tempo/Loki/Prometheus/Grafana and a bump checklist.
  Acceptance: version bumps follow documented verification. (Ties R-02/G-04.)

- [ ] **M-04: Clean-slate recovery. [PROPOSED]**
  Explicit opt-in reset for volumes/reports/config artifacts with safe defaults.
  Acceptance: destructive cleanup requires confirmation/flag; documented. (Ties A-17/D-05.)

- [ ] **M-05: Compose project isolation. [PROPOSED]**
  Use stable project naming / collision-avoidance with other local stacks.
  Acceptance: documented project name behavior; no accidental cross-stack operations.

## Backend query robustness (proposed)

- [ ] **N-01: Bounded timeouts/retries. [PROPOSED]**
  Prometheus/Loki/Tempo/health calls use explicit timeout/retry/backoff; no infinite hangs.
  Acceptance: timeout behavior is deterministic and tested.

- [ ] **N-02: Backend API/version guards. [PROPOSED]**
  Detect unsupported/changed backend API responses with clear errors and supported endpoint notes.
  Acceptance: version/API mismatch fails with actionable diagnostics.

- [ ] **N-03: Request redaction + target allowlist. [PROPOSED]**
  Restrict backend fetches to configured targets; never log auth headers/tokens/DB URLs.
  Acceptance: tests cover blocked targets and redacted errors. (Extends S-05/S-06.)

- [ ] **N-04: Connection diagnostics. [PROPOSED]**
  Map DNS/connect/TLS/timeout/unreachable failures to actionable messages and stable error categories.
  Acceptance: key failure modes have distinct diagnostics and exit categories.

## Report / diagnosis UX (proposed)

- [ ] **Y-01: Evidence links in reports. [PROPOSED]**
  Include Grafana/Tempo/Loki/Prometheus query URLs (or link payloads) derived from config in reports.
  Acceptance: links are local-only, copyable, and redacted of secrets.

- [ ] **Y-02: Diagnosis rule trace. [PROPOSED]**
  Expose "why diagnosed" rule IDs, inputs, confidence/limits; no opaque conclusions.
  Acceptance: diagnosis output cites rules/evidence used.

- [ ] **Y-03: Compare/diff output. [PROPOSED]**
  Stable human diff plus JSON delta for baseline vs fault runs.
  Acceptance: diff output is deterministic and schema-versioned.

- [ ] **Y-04: Report size limits/redaction. [PROPOSED]**
  Cap samples/log excerpts and support redaction for shareable reports.
  Acceptance: limits documented; no sensitive/host-specific leakage by default in share mode. (Extends S-06/D-03.)

- [ ] **Y-05: Markdown/HTML export. [PROPOSED]**
  Optional export derived from versioned JSON schema (no second source of truth).
  Acceptance: export matches JSON content; regeneration is deterministic.

## Test / CI maintainability (proposed)

- [ ] **Z-01: Test lanes. [PROPOSED]**
  Clear `unit`/`integration`/`e2e` targets; CI runs fast->slow; docs map commands to lanes.
  Acceptance: one documented command per lane; CI uses the same commands.

- [ ] **Z-02: Flake policy. [PROPOSED]**
  Define owner, retry budget, quarantine issue, and expiry for flakes; no silent retries.
  Acceptance: policy documented; retries are bounded and visible. (Sharpens Q-06.)

- [ ] **Z-03: Fixture/test isolation. [PROPOSED]**
  Use temp dirs, unique ports/project names, and deterministic clocks where practical.
  Acceptance: parallel/local reruns do not collide.

- [ ] **Z-04: Toolchain policy. [PROPOSED]**
  Pinned-toolchain-only (or explicit MSRV) documented and enforced across local/CI/containers.
  Acceptance: toolchain drift fails fast with a clear message. (Ties P0-06.)

- [ ] **Z-05: Runtime/flake telemetry. [PROPOSED]**
  Track e2e runtime and flake count in CI artifacts; lightweight, no vanity gate.
  Acceptance: trend data is visible from CI artifacts/logs.

## Then - Phase 2: CI observability test harness (proposed, after A)

Goal: let users assert observability behavior for their own OTel-instrumented service.

- [ ] **B-01: Bring-your-own target mode. [PROPOSED]**
  Allow checks against an external service/collector endpoints instead of only bundled demo apps.

- [ ] **B-02: Assertion commands. [PROPOSED]**
  `renzu assert trace|log|metric|alert` (names TBD) with machine-readable output and non-zero exit on failure.

- [ ] **B-03: CI recipe / GitHub Action. [PROPOSED]**
  Minimal workflow/example for running assertions in CI with saved artifacts.

- [ ] **B-04: Evidence output for CI. [PROPOSED]**
  JUnit/JSON artifact output, stable exit codes, and links/IDs for found telemetry.

- [ ] **B-05: Assertion spec format. [PROPOSED]**
  Declarative YAML/JSON checks for trace/log/metric presence with time window and selector fields.
  Acceptance: example spec runs locally and in CI.

- [ ] **B-06: Polling/timeout semantics. [PROPOSED]**
  Explicit wait, retry, and timeout behavior for eventually-consistent telemetry backends.
  Acceptance: flaky "not ingested yet" cases become bounded waits with clear failure output.

- [ ] **B-07: CI result artifacts. [PROPOSED]**
  Emit JUnit/JSON results and a compact summary for CI logs/artifacts.
  Acceptance: sample GitHub Actions workflow uploads and interprets results.

- [ ] **B-08: Reference "bring your own service" example. [PROPOSED]**
  Minimal example showing Renzu assertions against a non-bundled OTel-instrumented service.
  Acceptance: docs plus runnable example prove the harness is not demo-only.

- [ ] **B-09: Assertion spec schema. [PROPOSED]**
  Versioned YAML/JSON schema for trace/log/metric/alert checks (selector, time window, expect count/value).
  Acceptance: schema validated; invalid spec fails clearly.

- [ ] **B-10: Wait/retry/timeout policy. [PROPOSED]**
  Configurable polling with bounded timeout for eventual consistency.
  Acceptance: no infinite waits; "not ingested yet" becomes deterministic pass/fail.

- [ ] **B-11: Result artifacts. [PROPOSED]**
  JUnit plus JSON output, summary line, and evidence links/IDs.
  Acceptance: sample GitHub Actions workflow uploads artifacts.

- [ ] **B-12: Exit-code semantics. [PROPOSED]**
  Distinguish assertion failure, missing telemetry/backend unavailable, and invalid config/input.
  Acceptance: CI can branch on exit codes.

- [ ] **B-13: Multi-signal correlation assertions. [PROPOSED]**
  Assert trace->log and request->metric->trace linkages by ID/time window.
  Acceptance: catches broken correlation, not just presence.

- [ ] **B-14: Baseline threshold assertions. [PROPOSED]**
  Compare run metrics/latency/error rate against saved baseline or declared thresholds.
  Acceptance: regression fails with delta in output.

- [ ] **B-15: Bring-your-own-service example. [PROPOSED]**
  Minimal external OTel-instrumented app plus Renzu spec plus CI workflow.
  Acceptance: runnable outside the bundled demo services.

- [ ] **B-16: Auth/header support for backend endpoints. [PROPOSED]**
  Optional headers/token env vars for querying Tempo/Loki/Prometheus-compatible endpoints (secrets redacted).
  Acceptance: works with protected local/proxied endpoints; no secret logging.

- [ ] **B-17: `assert --dry-run/--explain`. [PROPOSED]**
  Show resolved backend/query/window without failing on missing data.
  Acceptance: useful for debugging specs; no false pass.

- [ ] **B-18: Reusable GitHub Action. [PROPOSED]**
  Wraps install/config/assert with stable inputs/outputs.
  Acceptance: sample workflow uses it with minimal YAML.

- [ ] **B-19: Evidence bundle export. [PROPOSED]**
  JSON plus summary plus links/IDs plus optional logs for CI artifacts.
  Acceptance: bundle is redacted and attachable.

- [ ] **B-20: Negative assertions. [PROPOSED]**
  "No matching error logs/spans/alerts in window" checks.
  Acceptance: supports absence assertions with explicit window semantics.

## Later - Phase 3: platform direction (proposed, blocked on A/B)

Do not start without maintainer approval. Revisit PRD non-goals before any of these.

- [ ] **C-01: Multi-node deployment / service discovery. [PROPOSED]**
- [ ] **C-02: Auth/RBAC/tenancy for UI/CLI/fault controls. [PROPOSED]**
- [ ] **C-03: Retention/tiering/alert routing. [PROPOSED]**
- [ ] **C-04: Managed backend adapters. [PROPOSED]**
- [ ] **C-05: Upgrade/migration compatibility. [PROPOSED]**

## Quality / guardrails

- [ ] **Q-01 (RV-11): Tighten E2E assertions.**
  Assert two-service topology/parent-child where claimed, and make link/reference checks explicit.

- [ ] **Q-02 (RV-12): Graceful shutdown.**
  Handle SIGTERM/SIGINT with drain plus telemetry flush; verify no dropped in-flight request on shutdown.

- [ ] **Q-03: Support matrix.**
  Document supported/unsupported platforms and the Linux-first smoke-test baseline.

- [ ] **Q-04: Docs/command drift check. [PROPOSED]**
  CI check for broken links and stale CLI command examples.
  Acceptance: docs drift fails CI.

- [ ] **Q-05: E2E against built images. [PROPOSED]**
  Run the e2e lane against `docker compose build` images, not only prebuilt/base assumptions.
  Acceptance: containerized toolchain/config regressions caught.

- [ ] **Q-06: Flake budget. [PROPOSED]**
  Track/deflake e2e timing-sensitive steps; bounded retries only where justified.
  Acceptance: no unbounded sleeps; flakes documented or fixed.

- [ ] **Q-07: Security baseline checks. [PROPOSED]**
  Keep gitleaks/cargo-deny/trivy meaningful; document threat model boundaries for the lab.
  Acceptance: checks green or findings explicitly triaged.

- [ ] **Q-08: Release verification. [PROPOSED]**
  Checksums and artifact smoke test in release workflow (when approved).
  Acceptance: published artifact runs `renzu --version` and `renzu doctor`.

- [ ] **V-05: Publish benchmark methodology.**
  No reproducible benchmark data/method yet.

## v0.1 finish line (proposed)

Consider v0.1 ready when these are done with real verification: **P0-01..P0-06, P0-08**, **A-01..A-06, A-08..A-10, A-12, A-19, A-24, A-26, A-30**, **S-01, S-02, S-06**, **T-01, T-03, T-05, T-06**, **L-01, L-03**, **D-01, D-03, D-06**, **O-01**, **R-01**, **G-04**, **E-02**, **N-01, N-03, M-04, Y-01, Z-01**, and **Q-01..Q-03, Q-05**. That gives green CI, a reproducible install/quickstart, one known-good incident walkthrough, stable machine-readable contracts, basic safety/evidence guardrails, a support bundle, run provenance, and bounded/reproducible diagnostics.

## Done (archive)

- MVP lab delivered: F-001..F-023, F-025, F-026 DONE; F-024 DEFERRED (see `docs/FEATURES.md`).
- `v0.0.0` tagged/pushed (`c8d29d3`).
- Historical audit/remediation items (CI-01, V-01..V-04/V-06..V-08, H-01..H-10, P-01..P-09, ADRs, RV fixes) completed or superseded; see git history and `docs/FEATURES.md` for evidence.
