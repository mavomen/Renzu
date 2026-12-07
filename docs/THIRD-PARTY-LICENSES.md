# Third-Party License Summary

Renzu is MIT licensed. See `LICENSE`. This document summarizes the
licenses of third-party container images orchestrated by Renzu and the
base images used to build Renzu service images.

Renzu orchestrates unmodified upstream images rather than redistributing
modified copies. No secrets, credentials, or tokens appear in logs.

## Container images orchestrated by Compose

| Image | Tag | License | Source |
|-------|-----|---------|--------|
| `grafana/tempo` | `2.6.0` | AGPL-3.0 | https://github.com/grafana/tempo |
| `prom/prometheus` | `v2.53.2` | Apache License 2.0 | https://github.com/prometheus/prometheus |
| `grafana/loki` | `3.0.0` | AGPL-3.0 | https://github.com/grafana/loki |
| `grafana/grafana` | `11.2.0` | AGPL-3.0 | https://github.com/grafana/grafana |
| `postgres` | `16.4` | PostgreSQL License | https://www.postgresql.org/about/licence/ |
| `prom/alertmanager` | `v0.27.0` | Apache License 2.0 | https://github.com/prometheus/alertmanager |
| `gcr.io/cadvisor/cadvisor` | `v0.50.0` | Apache License 2.0 | https://github.com/google/cadvisor |
| `prom/node-exporter` | `v1.8.2` | Apache License 2.0 | https://github.com/prometheus/node_exporter |

## Base images for Renzu service Dockerfiles

| Dockerfile | Base image | License | Source |
|------------|------------|---------|--------|
| `apps/gateway/Dockerfile` | `rust:1.97.0-slim` / `debian:bookworm-slim` | Various | https://hub.docker.com/_/rust |
| `apps/orders/Dockerfile` | `rust:1.97.0-slim` / `debian:bookworm-slim` | Various | https://hub.docker.com/_/rust |
| `deploy/otel-collector/Dockerfile` | `otel/opentelemetry-collector-contrib:0.113.0` | Apache License 2.0 | https://github.com/open-telemetry/opentelemetry-collector-contrib |

## AGPL-3.0 note

Grafana, Loki, and Tempo are licensed under AGPL-3.0. Renzu orchestrates
unmodified upstream images rather than redistributing modified copies.
If you plan commercial use, confirm your compliance obligations with a
lawyer.

## Rust crate dependencies

Rust crate licenses are recorded in `Cargo.lock` and can be inspected
with `cargo deny` (run in CI via the `cargo-deny` job).
