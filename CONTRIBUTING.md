# Contributing to Renzu

Renzu is a local-first observability laboratory at version `v0.0.0`.
The maintainer owns all architectural decisions. Propose, implement,
verify, and report — do not decide scope unilaterally.

## Getting started

1. Fork the repository and create a feature branch from `develop`.
2. Install the Rust toolchain pinned in `rust-toolchain.toml`.
3. Run the standard verification checks:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

4. Optionally start the local Compose stack:

   ```bash
   cp .env.example .env
   docker compose -f compose.yaml -f compose.local.yaml up -d
   ```

## Branch naming

Use lowercase, hyphen-separated, short descriptive names:

```text
feat/short-description
fix/short-description
refactor/short-desc
test/short-description
docs/short-description
chore/short-description
ci/short-description
perf/short-description
build/short-description
```

Examples: `feat/add-gateway-health-endpoint`,
`fix/trace-context-propagation`, `docs/update-architecture`.

## Commit format

```text
type(scope): commit message
```

Allowed types: `feat`, `fix`, `refactor`, `test`, `docs`, `chore`, `ci`,
`perf`, `build`. Imperative mood, lowercase, no trailing period, 72
characters or fewer on the subject line.

Example: `feat(gateway): add readiness endpoint`.

## Architectural decisions

The maintainer owns architectural decisions. Significant changes (stack
choices, backend selection, dependency migrations, scope changes) start
as ADR proposals in `docs/decisions/`, numbered sequentially
(`0001-...`). Do not implement P1 or P2 functionality without explicit
approval. Do not add features, abstractions, crates, or directories that
the current feature does not need.

## CI verification

Every push and pull request runs:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `docker compose config --quiet`
- gitleaks secret scan
- cargo-deny license/advisory check
- Trivy filesystem vulnerability scan (CRITICAL/HIGH)

## Pull requests

- Each PR builds and passes tests on its own.
- Do not mix unrelated changes in one PR.
- Do not commit generated artifacts, build output, or local environment
  files.
- Do not commit secrets, credentials, or tokens.
- All merges into `develop` or `main` use `--no-ff` (no fast-forward).
- The maintainer merges; contributors do not merge or push to
  `develop` or `main` directly.

## Security

Never commit secrets, credentials, or tokens. See `SECURITY.md` for the
reporting channel and fault API threat model.

## License

Renzu is MIT licensed. See `LICENSE`. Bundled container images carry
their own upstream licenses; see `docs/THIRD-PARTY-LICENSES.md`.
