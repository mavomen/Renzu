# Profiling Workflow (F-019)

This document describes how to profile the Renzu services for CPU, memory,
and async-task performance. Profiling is opt-in and adds no runtime overhead
when disabled.

## CPU profiling

CPU profiling uses [`perf`](https://perf.wiki.kernel.org/index.php/Main_Page)
(Linux `perf_events`), which is a standard kernel profiling tool. No Rust
crate is required in the service binary.

### Prerequisites

- Linux kernel with `perf_events` enabled
- `perf` binary installed (`linux-tools` package on Debian/Ubuntu)
- `perf_event_paranoid` set low enough to allow profiling (typically `1` or
  `-1`):

```bash
# Check current value
cat /proc/sys/kernel/perf_event_paranoid

# Temporarily lower it (requires root)
sudo sysctl -w kernel.perf_event_paranoid=1
```

### Capture a CPU profile

Build the gateway with the `profiling` feature disabled (the default) —
`perf` does not require any code changes:

```bash
cargo build --release -p gateway
```

Start the gateway (or the full environment via `renzu up`), then run a load
test while recording:

```bash
# Start the service
./target/release/gateway &

# Run a repeatable profiling workload
renzu load-test --scenario baseline --duration 60 --rate 100 \
    --url http://127.0.0.1:8080/health

# In another terminal, record CPU samples while the load test runs
sudo perf record -F 99 -a -g -- sleep 60
```

Inspect the results:

```bash
sudo perf report --stdio
```

Or generate a flamegraph:

```bash
sudo perf script | stackcollapse-perf.pl | flamegraph.pl > cpu.svg
```

### orders

Build the orders service with profiling disabled:

```bash
cargo build --release -p orders
```

Start the orders service (or the full environment via `renzu up`), then run a load test while recording:

```bash
# Start the service
./target/release/orders &

# Run a repeatable profiling workload
renzu load-test --scenario baseline --duration 60 --rate 100 \
    --url http://127.0.0.1:8081/health

# In another terminal, record CPU samples while the load test runs
sudo perf record -F 99 -a -g -- sleep 60
```

Inspect:

```bash
sudo perf report --stdio
```

### Overhead and limitations

- `perf` sampling adds minimal overhead (~1-3% at 99 Hz).
- Kernel stacks require `perf` to have access to `/proc/kallsyms`; without it,
  only user-space stacks are shown.
- `perf_event_paranoid` restrictions may require root.
- Results are machine-specific; do not compare profiles across different
  hardware or kernel versions.

## Memory investigation

Memory profiling uses [`valgrind massif`](https://valgrind.org/docs/manual/ms-manual.html)
(heap profiler) or [`heaptrack`](https://github.com/KDE/heaptrack). Both are
external tools that run the service under instrumentation.

### valgrind massif

```bash
valgrind --tool=massif ./target/release/gateway
ms_print massif.out.<pid>
```

### heaptrack

```bash
heaptrack ./target/release/gateway
heaptrack --annotate heaptrack.<pid>.gz
```

### Overhead and limitations

- Both tools slow the service significantly (5-50x). Do not use under load
  tests that measure latency or throughput.
- Results reflect the instrumented run, not production behavior.
- Use only for identifying allocation hotspots, not for measuring absolute
  memory usage under production load.

## Async-task performance

Async-task inspection uses [`tokio-console`](https://github.com/tokio-rs/console).
The gateway can be built with the `profiling` feature to enable
`console-subscriber`, which emits task telemetry that `tokio-console` reads.

### Build with profiling enabled

```bash
cargo build --release -p gateway --features profiling
```

### Start the service with console-subscriber

Set `RENZU_PROFILING=1` to initialize `console-subscriber` (default listen
address `127.0.0.1:6669`):

```bash
RENZU_PROFILING=1 ./target/release/gateway &
```

### Connect tokio-console

```bash
tokio-console --host 127.0.0.1 --port 6669
```

Inside `tokio-console`, use `t` to list tasks, `w` to view wakers, and `b`
to block the current task for inspection.

### Overhead and limitations

- `console-subscriber` adds per-task tracking overhead. Enable only when
  profiling async behavior; never in production.
- Requires the `tokio-console` binary installed separately
  (`cargo install tokio-console`).
- Task names are derived from the `#[instrument]` span name or the future
  type name; unnamed tasks appear as `<anonymous>`.

### orders

The orders service supports the same async-task profiling. Build with the
`profiling` feature:

```bash
cargo build --release -p orders --features profiling
```

Start with console-subscriber enabled:

```bash
RENZU_PROFILING=1 ./target/release/orders &
```

Connect `tokio-console` (default listen address `127.0.0.1:6669`):

```bash
tokio-console --host 127.0.0.1 --port 6669
```

The same `t`, `w`, and `b` keys apply inside `tokio-console`.

## Repeatable profiling workload

Use `renzu load-test` (F-017) to generate a consistent load profile:

```bash
# Baseline workload: 100 req/s for 60 seconds
renzu load-test --scenario baseline --duration 60 --rate 100

# Faulted workload: database latency scenario.
# The db-latency fault is injected in /ready; /health (the default target)
# does not inject latency, so the URL must be set explicitly.
renzu load-test --scenario db-latency \
  --url http://127.0.0.1:8080/ready --duration 60 --rate 100

# Concurrency workload: 20 concurrent clients
renzu load-test --scenario baseline --duration 60 --concurrency 20
```

Each run writes a report to `./reports/<run-id>.json` (F-018) that records
the scenario, duration, rate/concurrency, request counts, throughput, and
latency statistics. Pair the report with the profiling capture so results are
traceable to a specific workload.

## Verifying profiling works

### Gateway

1. Start the environment: `renzu up`
2. Build the gateway: `cargo build --release -p gateway`
3. Start the gateway: `./target/release/gateway &`
4. Run the workload: `renzu load-test --scenario baseline --duration 30 --rate 50`
5. Capture CPU samples in parallel: `sudo perf record -F 99 -g -- sleep 30`
6. Inspect: `sudo perf report --stdio`
7. Save the report: `renzu report <run-id>`

Profiling is considered working when `perf report` shows gateway frames
(e.g., `axum`, `tokio`, `reqwest`) and the experiment report contains the
workload parameters used during capture.

### orders

1. Start the environment: `renzu up`
2. Build orders with profiling: `cargo build --release -p orders`
3. Start orders: `./target/release/orders &`
4. Run the workload: `renzu load-test --scenario baseline --duration 30 --rate 50`
5. Capture CPU samples in parallel: `sudo perf record -F 99 -g -- sleep 30`
6. Inspect: `sudo perf report --stdio`
7. Save the report: `renzu report <run-id>`

Profiling is considered working when `perf report` shows orders frames
(e.g., `axum`, `tokio`, `reqwest`) and the experiment report contains the
workload parameters used during capture.

---

# Resource and Telemetry Overhead Analysis (F-026)

`renzu measure-overhead <scenario>` measures the CPU and memory overhead of
running a load test, with optional comparison between telemetry-enabled and
telemetry-disabled modes. Measurements read process resource usage from
`/proc` (Linux-only).

## Basic usage

Measure the CLI process overhead during a load test:

```bash
renzu measure-overhead --scenario baseline --duration 30 --rate 50
```

Output (human-readable by default):

```text
Overhead measurement for scenario baseline (30s)
  target:            http://127.0.0.1:8080/health
  measured pid:      none
  telemetry on:      true
  rate:              50 rps
  CPU user delta:    0.450 s
  CPU system delta:  0.120 s
  VmRSS delta:       8192 kB
  requests:          1500 total, 1485 successful, 15 failed
  throughput:        49.5 rps
  error rate:        1.0%
```

Use `--json` for machine-readable output:

```bash
renzu measure-overhead --scenario baseline --duration 30 --rate 50 --json
```

## Measuring a service process (`--pid`)

To measure a running gateway service instead of the CLI, pass `--pid`:

```bash
# Start the gateway with telemetry enabled
RENZU_TELEMETRY_ENABLED=true ./target/release/gateway &
GATEWAY_PID=$!

# Measure with telemetry on
renzu measure-overhead --scenario baseline --duration 30 --rate 50 \
    --pid $GATEWAY_PID --telemetry-on true

# Restart the gateway with telemetry disabled
kill $GATEWAY_PID
RENZU_TELEMETRY_ENABLED=false ./target/release/gateway &
GATEWAY_PID=$!

# Measure with telemetry off
renzu measure-overhead --scenario baseline --duration 30 --rate 50 \
    --pid $GATEWAY_PID --telemetry-on false
```

Compare the two results to quantify telemetry overhead (CPU and memory delta
difference between the two runs).

## Telemetry toggle (`RENZU_TELEMETRY_ENABLED`)

Set `RENZU_TELEMETRY_ENABLED=false` to disable all OTLP telemetry export in
the gateway (traces, metrics, logs) and the Prometheus metrics layer. Default
is `true`.

```bash
RENZU_TELEMETRY_ENABLED=false ./target/release/gateway
```

When disabled, the gateway skips tracer provider, meter provider, log provider,
and exporter initialization entirely, resulting in zero telemetry export
overhead.

## Measurement model

- CPU time is read from `/proc/<pid>/stat` (utime + stime, converted using
  `CLK_TCK`).
- Resident set size is read from `/proc/<pid>/status` (`VmRSS`, in kB).
- Deltas are computed by sampling before and after the load test.
- Linux-only: requires the `/proc` filesystem.

## Known limitations

- Measures `/proc/self` (the CLI) by default; service-side overhead requires
  `--pid` with a running gateway process.
- Telemetry on/off comparison for service-side overhead requires restarting
  the gateway with different `RENZU_TELEMETRY_ENABLED` values between runs.
- Results are machine-specific; do not compare across different hardware or
  kernel versions.
- Distinguish observed deltas from causal conclusions; many factors affect
  resource usage beyond telemetry itself.

---

# Benchmark Methodology (V-05)

This section defines the reproducible benchmark methodology for Renzu CLI
commands that produce quantitative results: `renzu load-test` (F-017),
`renzu measure-overhead` (F-026), and `renzu scenario run` / `renzu compare`
(F-016 / F-020). Every published benchmark result must include the fields
below so others can reproduce it. Single-run headline numbers are not
acceptable; report the range or distribution across repetitions.

## Required benchmark fields

Every benchmark report must state:

| Field | Description |
|-------|-------------|
| Hardware | CPU model and core count, RAM, disk/SSD type, kernel version, OS distribution |
| Software | Rust toolchain version (from `rust-toolchain.toml`), workspace crate versions, Docker Engine and Compose versions (if Compose is used) |
| Workload shape | Scenario name, duration (seconds), rate (requests/second), concurrency, target URL, open-loop vs closed-loop |
| Warm-up | Number of warm-up runs performed, discard policy for warm-up results |
| Repetitions | Number of repetitions, how variance is reported (mean ± std, min/max) |
| Raw data | Path to saved reports (`./reports/<run-id>.json`), which fields were preserved, retention policy |
| Reporting | No single-run headline numbers; report range/distribution across repetitions |

## Reproducible command templates

### Load test (`renzu load-test`)

Generates HTTP traffic against a target URL while a scenario fault is enabled,
then measures request counts, errors, throughput, and latency percentiles.

```bash
# Baseline workload (no fault)
cargo run -p renzu -- load-test --scenario baseline \
  --duration 30 --rate 20 --url http://127.0.0.1:8080/health

# Faulted workload (database latency injected via /ready)
cargo run -p renzu -- load-test --scenario db-latency \
  --duration 30 --rate 20 --url http://127.0.0.1:8080/ready

# Compare baseline vs faulted reports
cargo run -p renzu -- compare <baseline-run-id> <db-latency-run-id>
```

Each run writes a JSON report to `./reports/<run-id>.json` (overridable via
`RENZU_REPORTS_DIR`) recording scenario, duration, rate/concurrency, request
counts, throughput, latency percentiles (p50/p95/p99), and telemetry
references.

### Overhead measurement (`renzu measure-overhead`)

Measures CPU and memory overhead of running a load test, with optional
comparison between telemetry-enabled and telemetry-disabled modes.

```bash
# CLI process overhead with telemetry on
cargo run -p renzu -- measure-overhead --scenario baseline \
  --duration 30 --rate 50

# Service-side overhead with telemetry on vs off (requires restarting gateway
# with different RENZU_TELEMETRY_ENABLED values between runs)
cargo run -p renzu -- measure-overhead --scenario baseline \
  --duration 30 --rate 50 --pid $GATEWAY_PID --telemetry-on true
```

### Scenario run (`renzu scenario run` + `renzu compare`)

Runs a registered scenario against a target environment and saves a report.

```bash
cargo run -p renzu -- scenario run <name>
cargo run -p renzu -- compare <run-id-a> <run-id-b>
```

## Example result format

A published benchmark result should include, at minimum:

```markdown
| Hardware | 4-core Intel Xeon, 8 GiB RAM, NVMe SSD, Linux 6.x |
| Software | Rust 1.97.0 (edition 2021), Docker Compose V2 |
| Workload | scenario=db-latency, duration=30s, rate=20 rps, target=/ready |
| Warm-up  | 2 runs discarded |
| Repetitions | 5 runs, reported as mean ± std |
| Raw data | ./reports/db-latency-*.json retained for 30 days |
| Result   | p95 latency: 240ms ± 15ms (baseline: 12ms ± 1ms) |
```

Do not report a single-run number without the repetition count and variance.

