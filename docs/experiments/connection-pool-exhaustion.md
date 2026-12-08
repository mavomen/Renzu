# Connection-pool exhaustion cascade — published incident

**Status:** Published (manual reproduction required; see limitations below)

## Summary

A connection-pool exhaustion cascade occurs when an application's database
connection pool is depleted faster than connections can be recycled. The
gateway's `DatabaseConnectionFailure` fault models the initial outage: the
database becomes unreachable, `/ready` reports `not ready`, and in-flight
requests fail or time out. As connections trickle back into the pool, recovery
is uneven — some requests succeed slowly (elevated latency) while others time
out. The `CascadingFailure` fault (database latency + downstream timeout)
models this uneven recovery phase.

This incident reproduces that pattern end to end using Renzu's scenario and
load-test commands, saves a JSON report, and links the trace/log/metric
signals in Tempo, Loki, and Prometheus.

## Reproduction

Prerequisites: Docker Engine with Compose V2, Rust toolchain
(`rust-toolchain.toml`, currently 1.97.0).

```bash
# 1. Build and test the Rust workspace.
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 2. Start the local observability environment.
cp .env.example .env
docker compose -f compose.yaml -f compose.local.yaml up -d

# 3. Run a baseline load test against /ready (the endpoint where the
#    database-connection fault degrades readiness).
cargo run -p renzu -- load-test --scenario baseline \
  --url http://127.0.0.1:8080/ready --duration 30 --rate 20
# -> run id: baseline-<timestamp>

# 4. Run the connection-pool-exhaustion scenario against the same endpoint.
cargo run -p renzu -- load-test --scenario connection-pool-exhaustion \
  --url http://127.0.0.1:8080/ready --duration 30 --rate 20
# -> run id: connection-pool-exhaustion-<timestamp>

# 5. Compare baseline vs faulted.
cargo run -p renzu -- compare baseline-<timestamp> connection-pool-exhaustion-<timestamp>

# 6. Inspect the faulted report.
cargo run -p renzu -- report connection-pool-exhaustion-<timestamp>

# 7. Tear down.
docker compose -f compose.yaml -f compose.local.yaml down -v
```

## Expected telemetry signals

| Signal | Where to look | What to expect during the fault |
|--------|--------------|---------------------------------|
| `/ready` status | `http://127.0.0.1:8080/ready` | `not ready` while `DatabaseConnectionFailure` is active |
| Span/log export failures | `/ready` JSON (`span_export_failures`, `log_export_failures`) | Non-zero, rising during the fault |
| Request errors | Prometheus `renzu_http_requests_total` | Error count increases during the fault |
| Latency p95 | Prometheus / saved report p95_ms | Elevated during the uneven-recovery phase |
| Connection errors | Loki application logs | `connection refused` / `database unavailable` entries |
| Slow spans | Tempo trace search | Spans on `/ready` with elevated duration |

## Analysis

1. **Initial outage**: When `DatabaseConnectionFailure` is enabled, the
   gateway can no longer reach PostgreSQL. `/ready` flips to `not ready`,
   and requests to `/ready` fail quickly. The saved report shows a high
   error rate and low throughput.

2. **Uneven recovery**: As the connection pool recovers, some connections
   succeed while others time out. The `CascadingFailure` composition
   (database latency + downstream timeout) captures this: p95 latency rises
   while the error rate stays elevated but below 100%.

3. **Fault cleanup**: The fault TTL (default 300s, or `RENZU_FAULT_TTL_SECONDS`)
   guarantees the fault auto-expires even if the runner crashes. `disable_fault`
   always runs after the load test, so the environment recovers.

4. **Report artifacts**: `renzu load-test` writes
   `./reports/<run-id>.json` with request counts, latency percentiles,
   throughput, and telemetry references (Tempo/Grafana links). Use
   `renzu report <run-id>` to inspect it without re-running the load test.

## Limitations

- **No live telemetry data**: This document cannot include real Tempo traces,
  Loki logs, or Prometheus samples because Docker is not available in this
  environment. Reproduce manually using the steps above to capture actual
  signals.
- **CascadingFailure composition**: The incident scenario uses
  `FaultType::CascadingFailure` (database latency + downstream timeout) rather
  than a dedicated connection-exhaustion fault kind. This models the
  uneven-recovery phase using existing fault types; no new `FaultType` variant
  was added.
- **Best-effort trace links**: Report Tempo/Grafana links use client-generated
  `traceparent` IDs and depend on export timing; they may not resolve if the
  trace was not yet exported when the link is followed.

## Related

- `apps/renzu/src/scenarios/mod.rs` — `connection-pool-exhaustion` scenario
- `apps/renzu/src/scenarios/runner.rs` — fault enable/cleanup, TTL auto-expiry
- `apps/renzu/src/loadgen.rs` — load test + report generation
- `docs/fault-control-api.md` — fault-control HTTP contract
- `README.md` — quickstart and incident investigation walkthrough
