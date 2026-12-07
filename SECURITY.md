# Security

## Reporting security vulnerabilities

Please report security vulnerabilities through GitHub Security Advisories
in this repository. Do not disclose vulnerabilities publicly until they
have been reviewed and addressed by the maintainer.

## Fault API threat model

The `renzu` gateway exposes fault-control endpoints under `/faults/*`
(`/faults/database-latency`, `/faults/otel-collector`, `/faults/downstream-timeout`,
and `/faults/control`). These endpoints allow an operator to inject
controlled failures into the observability lab for investigation purposes.

### Who can call `/faults/*`

Fault-control endpoints are **disabled by default** unless
`RENZU_FAULT_API_TOKEN` is set. When set, enabled fault endpoints require
that token as a bearer credential:

- Missing token → `404 Not Found`
- Missing or wrong bearer token → `401 Unauthorized` with
  `WWW-Authenticate: Bearer`
- Matching token → `200 OK`

### Blast radius

- Faults are scoped to the single gateway process. Orders is unaffected
  unless the fault targets inter-service communication (for example,
  `otel-collector` prevents span/log export from both services).
- Faults expire automatically after a bounded `ttl_seconds` (1–3600,
  default 300). A crashed runner leaving a fault active is recovered
  when the TTL elapses.
- Enable, disable, and expiry events are emitted as structured
  `gateway::fault_audit` logs.
- TTL state is in-memory; a gateway restart clears active faults.

### Host publication

- All published host ports in `compose.yaml` are bound to `127.0.0.1`
  only. The fault endpoints are not exposed on any public interface.
- Containers on the Compose network can reach the gateway at
  `gateway:8080`, but host publication is loopback-only.

### Secrets

- Renzu never logs secrets, credentials, tokens, or sensitive payloads.
  The PostgreSQL URL is redacted in `Config` Debug output
  (`database_url: [REDACTED]`).
- The base `compose.yaml` publishes no PostgreSQL host port and requires
  Grafana credentials from the environment (`GF_SECURITY_ADMIN_USER` /
  `GF_SECURITY_ADMIN_PASSWORD`).
- `.env` is gitignored and generated with mode 0600 on first `renzu up`.

## CI supply-chain scanning

- **gitleaks**: Scans for committed secrets on every push/pull request.
- **cargo-deny**: Checks dependency licenses and advisories.
- **Trivy**: Filesystem vulnerability scan (CRITICAL/HIGH severity).
