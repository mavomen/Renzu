# Renzu Competitive Positioning

**Version:** v0.0.0  
**Status:** Draft — accurate for the MVP only  
**Purpose:** State what Renzu does and does not compete on, so the project is not oversold.

## What Renzu is

Renzu is a local-first observability laboratory for reproducing and investigating failures in a small distributed system. It runs on one developer machine under Docker Compose and is controlled through a Rust CLI (`renzu`).

The MVP contains two toy Rust/Axum services (gateway and orders), a PostgreSQL dependency, and an OpenTelemetry telemetry pipeline feeding Tempo (traces), Prometheus (metrics), and Loki (logs). The `renzu` CLI drives environment lifecycle, fault-injection scenarios, load generation, experiment reports, and comparisons between baseline and faulted runs.

Renzu orchestrates unmodified upstream images (OpenTelemetry Collector, Tempo, Prometheus, Grafana, Loki, PostgreSQL). It does not replace or reimplement any of them.

## What Renzu is not competing on

- **Workload realism.** The gateway and orders services are toy implementations used to exercise telemetry, fault injection, and observability tooling. They do not represent a realistic production workload. Results from Renzu load tests and scenario runs are not generalizable to production systems.
- **Fault breadth.** Renzu implements a small, bounded set of injected faults (database latency, controlled error rate, downstream timeout, telemetry export blocking). It does not aim to reproduce every failure mode a production system can encounter.
- **Production scale.** Renzu runs on a single host via Docker Compose with loopback-only ports, no high availability, no horizontal scaling, no multi-tenancy, no authentication beyond a local fault-API token, and no remote object storage.
- **Custom storage backends.** Renzu does not implement its own time-series database, tracing backend, or log store. Retention, tiering, downsampling, and query semantics follow the configured upstream versions.
- **Production readiness.** Local demonstrations do not establish production readiness. Renzu has no releases, no published images, and no service-level commitments.

## Comparison point: OpenTelemetry Demo

The closest public comparison is the OpenTelemetry Demo (often packaged as the "astronomy shop" reference application). It offers a more realistic workload, more services, broader ecosystem reach, and more realistic telemetry volume than Renzu's two-service lab. Renzu does not claim to match that workload realism.

This comparison is an external observation about the OpenTelemetry Demo project, not a claim verified against its internals. Renzu does not fork, copy, or depend on that project.

## Renzu's defensible position

Renzu does not win on scale or realism. Its defensible position is:

- **Telemetry-assertion focus.** The project is built around the question "did the telemetry actually arrive and is it queryable?" — traces retrievable by ID, logs containing trace IDs that resolve to Tempo traces, metrics that produce queryable counters, and saved reports that link to telemetry evidence. Experiment reports distinguish missing telemetry from healthy behavior rather than silently misrepresenting it.
- **Safety posture.** All published host ports bind to `127.0.0.1` by default. No secrets or credentials are committed. Sensitive data is redacted from logs and reports by default. Fault-control endpoints are disabled unless `RENZU_FAULT_API_TOKEN` is set and require that token as a bearer credential. Container images are pinned to explicit tags; no `:latest` usage.
- **Small, readable, forkable codebase.** Renzu is deliberately small: two services, a Collector pipeline, a CLI, and a load generator. A team can read the whole thing, fork it, and extend it for their own distributed-observability learning or internal tooling without inheriting a large platform surface area.

## Cross-references

- `docs/LIMITATIONS.md` — what Renzu does not do (not a production platform, not a backend replacement, local-only, no autonomous remediation, no guaranteed cross-signal correlation, no profiler).
- `docs/PRD.md` §3.2 — non-goals (no production SaaS, no custom backends, no production-readiness claims from local demos).
- `docs/ARCHITECTURE.md` — system boundaries, data flow, and incremental build plan.
- `docs/FEATURES.md` — feature backlog, status, and verification notes.
- `SECURITY.md` — security reporting channel and fault API threat model.

## Known limitations

- Local-machine measurements are not general performance guarantees.
- Cross-signal correlation is not guaranteed: Loki stores trace IDs in log lines rather than as indexed labels, and trace-to-log UI linking is not configured.
- Renzu has no built-in profiler (Pyroscope, Parca, or equivalent); trace-to-profile correlation is deferred.
- There are no releases or published container images at `v0.0.0`.
