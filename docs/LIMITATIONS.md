# Renzu Limitations

Renzu is an MVP observability laboratory at version `v0.0.0`. It is a
development lab for reproducing and investigating failures in a small
distributed system. It is **not** a production monitoring platform.

## Not a production monitoring platform

Renzu is intentionally local-first. It does not provide high availability,
horizontal scaling, multi-tenancy, authentication, RBAC, or remote
object storage. All services run on a single host via Docker Compose.
Do not deploy Renzu to production workloads.

## Not a replacement for Prometheus, Grafana, Loki, or Tempo

Renzu orchestrates unmodified upstream images of Prometheus, Grafana,
Loki, and Tempo. It does not replace, reimplement, or modify those
backends. Retention, tiering, downsampling, and query semantics follow
the configured upstream versions, not Renzu-specific defaults.

## Local-only

Renzu binds all published host ports to `127.0.0.1` by default. The base
`compose.yaml` publishes no PostgreSQL host port and requires Grafana
credentials from the environment. Remote access, service discovery,
multi-host deployment, and federation are not supported in this MVP.

## No business-value workload

The gateway and orders services are toy implementations used to exercise
telemetry, fault injection, and observability tooling. They do not
represent a realistic production workload. Results from Renzu load tests
and scenario runs are not generalizable to production systems.

## No autonomous remediation

Renzu does not autonomously remediate incidents. Fault injection,
scenario execution, and load testing are manually triggered through the
`renzu` CLI or scenario definitions. The `renzu diagnose` command
produces hypotheses only; its output is a hypothesis, not a finding, and
it never modifies the environment.

## No guaranteed cross-signal correlation

Renzu does not guarantee cross-signal correlation between logs, metrics,
and traces. Trace IDs are stored in log lines rather than as indexed
labels in Loki. Grafana provisions a log-to-trace derived field, but
trace-to-log UI linking is not configured. Requests arriving without a
valid `traceparent` start a new root trace; only requests carrying trace
context are joined across services.

## No profiler

Renzu has no built-in profiler (Pyroscope, Parca, or equivalent).
Trace-to-profile correlation (F-024) is deferred and is not part of this
MVP.

## State and persistence

- Telemetry export failure counters never reset while a process runs; a
  restart is required to clear them after a transient export outage.
- Loki application OTLP log streams are labeled
  `service_name=unknown_service`; `traceid` and `spanid` are stored in
  the log line rather than as indexed labels.
- TTL state for fault injection is in-memory, so a gateway restart
  clears active faults.

## Resource constraints

The default Compose configuration requires approximately 3.75 GiB RAM
and 3.75 CPU cores for container limits. All eight services must run
concurrently.

## No releases or published images

There are no releases or published container images at `v0.0.0`. The
first tagged release (P-09) requires maintainer approval and is not yet
cut.
