# Repository Instructions (`operator`)

## Scope
Official Suyori Kubernetes operator (`suyori-operator`, `Apache-2.0`) defining `suyori.io/v1alpha1` CRDs, a pure declarative schema-validating compiler, and a `kube::runtime::Controller` Server-Side Apply reconciler.

## Rules
- Preserve `Apache-2.0` licensing across the crate and strictly permissive dependencies; never depend on copyleft (`AGPL-3.0-or-later`, `GPL-*`) crates such as `core`.
- Maintain `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, and zero `.unwrap()` / `.expect()` calls in library and binary paths.
- Keep embedded `schemas/v1/*.schema.json` synchronized with `suyori-project/contracts` (`MIT OR Apache-2.0`).
- Preserve HA fail-fast invariants (`ha_mode: true` rejects `in_memory` backends), nonroot distroless Deployment security contexts, and port `9090` `NetworkPolicy` isolation.
- Never log or embed secret values; reference mounted secret files exclusively via `file:///run/secrets/...` URIs.
- Remain strictly protocol-generic; never reference private repositories, unofficial scrapers, or commercial debrid providers.

## Validation
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, and `cargo-deny check` before pushing.
- Sign commits with SSH (`git commit -S`).
