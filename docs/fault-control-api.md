# Fault-Control API

The fault-control API lets operators and scenario runners inject faults into
Renzu services at runtime. Every fault is opt-in: the `/faults/*` routes are
registered only when `RENZU_FAULT_API_TOKEN` is set at gateway startup, and
every request must present a matching bearer token.

## Base URL

Local development: `http://127.0.0.1:8080`

## Authentication

Every fault-control request must include:

```
Authorization: Bearer <RENZU_FAULT_API_TOKEN>
```

Without a valid token, the gateway returns `401 Unauthorized` with a
`WWW-Authenticate: Bearer` header.

## Endpoints

### Enable a fault

```
POST /faults/{kind}?ttl_seconds={ttl}&source={source}
```

- `{kind}` — one of the supported fault kinds (below).
- `ttl_seconds` — fault lifetime in seconds (1–3600). Required.
- `source` — free-text provenance label (e.g. `cli`, `runner`, `scenario`).

Body: none required. `ControlledError` accepts an optional JSON body
`{"message": "..."}` for the controlled error message.

Response `200 OK` on success. `401 Unauthorized` if the token is missing or
invalid. `404 Not Found` if the fault-control API is disabled (no token
configured) or the fault kind is unknown.

### Disable a fault

```
DELETE /faults/{kind}?source={source}
```

Response `200 OK` on success. Same error semantics as enable.

## Supported fault kinds

| Kind | Effect |
|------|--------|
| `database-latency` | Adds latency to database calls. |
| `downstream-timeout` | Injects a timeout on downstream (orders) calls. |
| `controlled-error` | Returns a controlled error from the gateway. |
| `otel-collector` | Makes the telemetry collector unavailable; the app still responds. |
| `database-connection` | Breaks database connectivity; the gateway degrades. |

## TTL auto-expiry

Every enabled fault carries a TTL. When the TTL elapses, the fault is
automatically disabled and an audit event is emitted with action `expire` and
source `ttl`. This is the dead-man's switch: a crashed runner cannot leave a
fault active indefinitely.

## Audit log

Every fault state change (enable, disable, expire) emits a structured event to
the `gateway::fault_audit` tracing target with fields:

- `action` — `enable`, `disable`, or `expire`
- `fault` — fault kind
- `source` — provenance label from the request
- `ttl_seconds` — TTL (enable only)
- `expires_at_unix_secs` — absolute expiry time (enable only)
- `message` — `"fault state changed"`

## Non-Rust services

The contract above is language-agnostic. Any service that exposes these
endpoints over HTTP can be a Renzu target. The runner resolves targets through
its `TargetRegistry`; the default target is `local` (the gateway at
`http://127.0.0.1:8080`). Additional targets can be added by registering them
in the target registry with their base URL and supported fault kinds.
