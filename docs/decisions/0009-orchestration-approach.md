# ADR-0009: Orchestration approach

**Status:** Accepted  
**Deciders:** Renzu maintainer  
**Date:** 2026-12-06

## Context

P-01 (multi-environment support) requires `renzu` to orchestrate environments
beyond local Docker Compose, specifically Kubernetes via Kustomize. The existing
`run_up`/`run_status`/`run_down` functions in `apps/renzu/src/lib.rs` directly
invoke `docker compose` via `std::process::Command` with no abstraction.

TODO.md listed ADR-01 ("Orchestration approach") as VERIFIED/Accepted, citing
`docs/decisions/0001-reference-recon.md`. That ADR is actually about reference
repository reconnaissance (F-001), not orchestration. No orchestration ADR
existed, and no `Orchestrator` trait or Kubernetes implementation was present.

## Decision

Introduce an `Orchestrator` trait in `apps/renzu/src/lib.rs` with three
methods: `up()`, `status()`, `down()`. Implementations:

- `ComposeOrchestrator` (target `local`): invokes `docker compose` with the
  base `compose.yaml` plus the opt-in `compose.local.yaml` overlay. This is
  the existing behavior, moved into the trait impl.
- `K8sOrchestrator` (target `k8s`): invokes `kubectl apply/delete/get -k`
  against Kustomize overlays under `deploy/kustomize/overlays/<target>/`.
  Commands are built as argument arrays (never shell strings).

A `--target` flag (values: `local`, `k8s`; default: `local`) is added to the
`up`, `status`, and `down` subcommands. The flag is command-specific, not
global, since only orchestration commands are target-aware.

The `Config` struct gains `target`, `kustomize_dir`, and `registry` fields.
Target-specific config files (`renzu.{target}.json`) overlay `renzu.json` in
the config loading precedence.

## Rationale

- A trait keeps `docker compose` and `kubectl` invocation behind a common
  interface, avoiding free-form shell string construction in command handlers.
- Command-specific `--target` (rather than global) keeps the change focused:
  `scenario`, `load-test`, `report`, etc. operate on local reports/gateway
  regardless of the environment.
- Kustomize is chosen over Helm for K8s overlays: simpler, kubectl-builtin,
  and sufficient for the MVP's overlay needs.
- `ghcr.io/mavomen` is the target registry for Renzu-built images, matching
  the H-10 release plan.

## Consequences

- `kubectl` must be installed for `--target k8s` to work; `docker compose`
  must be installed for `--target local`.
- K8s manifests cannot be tested against a real cluster in CI; they are
  validated syntactically via `kubectl --dry-run=client` when available and
  via unit tests that verify `kubectl` command construction.
- The TODO.md ADR-01 entry is corrected: it no longer cites
  `0001-reference-recon.md` (which is about reference repo reconnaissance).
  The orchestration ADR is this document (0009).

## Alternatives considered

- **Compose-only, no trait**: Rejected because P-01 requires K8s support and
  a trait avoids duplicating dispatch logic.
- **Helm chart**: Rejected because Kustomize is simpler and kubectl-builtin,
  with no Helm dependency required.
- **Global `--target` flag**: Rejected because non-orchestration commands
  (`scenario`, `load-test`, `report`) are not environment-aware.

## Related

- P-01 in TODO.md
- `apps/renzu/src/lib.rs` — `Orchestrator` trait and implementations
- `apps/renzu/src/config.rs` — `target`, `kustomize_dir`, `registry` fields
- `deploy/kustomize/` — Kustomize base and overlays
