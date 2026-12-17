# Third-Party Notices

`suyori-project/operator` is licensed under `Apache-2.0`.

Embedded Draft 2020-12 JSON Schemas in `schemas/v1/` are sourced from `suyori-project/contracts` (`MIT OR Apache-2.0`).

Key direct dependencies (all permissively licensed; enforced via `deny.toml` and `cargo-deny` in CI):
- `kube`, `k8s-openapi` (Apache-2.0) — Kubernetes client, controller runtime, and OpenAPI object bindings
- `clap`, `futures`, `serde`, `serde_json`, `serde_norway`, `sha2`, `thiserror` (MIT OR Apache-2.0)
- `jsonschema`, `schemars`, `tokio`, `tracing`, `tracing-subscriber` (MIT)
