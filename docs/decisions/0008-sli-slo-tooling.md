# ADR-0008: Defer dedicated SLO/SLI tooling (sloth / pyrra) until F-022

**Status:** Accepted
**Deciders:** Renzu maintainer
**Date:** 2026-12-03

## Context

P-05 adds direct Prometheus scraping for the gateway and orders services and a
deep-integration Grafana dashboard. Service-level objective (SLO) and
service-level indicator (SLI) reporting is tracked as F-022, which belongs to
Stage E ("extend after MVP acceptance") in `docs/FEATURES.md`. Two candidate
tools for computing SLIs/SLOs from Prometheus metrics are:

- **sloth** (Zenika): generates Prometheus recording rules and alerts from a
  YAML SLO definition; purpose-built for SLO burn-rate alerting.
- **pyrra** (SoundCloud): stores SLO definitions and error budgets as Prometheus
  recording rules; Pushgateway-based error budget export.

Neither is currently a dependency, and no SLO/SLI dashboards or recording rules
beyond the existing `renzu-sli.yml` / `renzu-slo.yml` exist yet.

## Decision

Defer adopting a dedicated SLO/SLI tool. Do not add sloth or pyrra in P-05.

- Continue maintaining SLIs/SLOs as raw Prometheus recording rules
  (`deploy/prometheus/rules/renzu-sli.yml`, `renzu-slo.yml`) and the existing
  `renzu_http_*` metric-based dashboards.
- Re-evaluate sloth vs pyrra when F-022 (SLO and error-budget reporting) is
  scheduled, choosing based on alerting needs, error-budget export requirements,
  and operational overhead.

## Reasoning

- F-022 is Stage E / post-MVP; adding sloth or pyrra now would implement
  functionality ahead of its agreed stage, violating "one feature, one task"
  and dependency order in AGENTS.md §2.
- Introducing a new tool requires operations runbooks, CI validation, and
  dashboards that are out of scope for P-05.
- Raw Prometheus recording rules are sufficient for the MVP metrics dashboards
  added in P-05 and the SLIs already defined in F-021.

## Consequences

### Positive

- No new dependency, configuration surface, or operational runbook in P-05.
- Keeps P-05 scoped to Prometheus scraping and Grafana deep integration.

### Negative / trade-offs

- SLO burn-rate alerting and error-budget export remain manual until F-022.
- Re-evaluation may introduce migration work if sloth/pyrra rule formats differ
  from the raw rules maintained here.

## Related work

- F-021: Service-level indicators.
- F-022: SLO and error-budget reporting.
- P-05: Prometheus and Grafana deep integration.
