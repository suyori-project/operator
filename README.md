# Suyori Kubernetes Operator

> **Status:** Pre-alpha Kubernetes operator — paused pending Milestone 1. CRD definitions and YAML compiler are unit-tested, while the live controller lacks finalizers, leader election, health/metrics endpoints, RBAC manifests, and real Kubernetes API integration tests. See [issue #1](https://github.com/suyori-project/operator/issues/1) and the [Suyori Roadmap](https://github.com/orgs/suyori-project/projects/1).

Declarative Kubernetes operator (`suyori-operator`) for [Suyori](https://github.com/suyori-project), licensed under `Apache-2.0`.

`suyori-operator` compiles namespaced `suyori.io/v1alpha1` Custom Resources into Draft 2020-12 JSON Schema–validated Suyori v1 YAML configurations and reconciles hardened Kubernetes workloads using Server-Side Apply.

## Custom Resource Definitions (`suyori.io/v1alpha1`)

- **`SuyoriInstance`** — Declares a `suyori-core` deployment, replica count, high-availability mode (`ha_mode`), PostgreSQL and security secret references, infrastructure backends, listener ports (`8080` public, `9090` isolated ops), identity/RBAC rules, metadata precedence, library sync trackers, ranking profiles, and delivery policies.
- **`SuyoriPlugin`** — Attaches an out-of-process ConnectRPC plugin endpoint, capability categories, timeouts, concurrency limits, secret file references, and opaque configuration to a `SuyoriInstance`.
- **`SuyoriSmartView`** — Declares typed SmartView predicate AST definitions compiled into `smart-views.yaml`.
- **`SuyoriShelfLayout`** — Declares profile override policy and home/discover presentation shelf layouts compiled into `shelves.yaml`.

## Managed Resources

For each valid `SuyoriInstance`, the operator applies:

- **`ConfigMap` (`suyori-<name>-config`)** containing schema-validated `config.yaml` (plus `smart-views.yaml` and `shelves.yaml` when declared) and a deterministic `suyori.io/config-sha256` annotation.
- **`Deployment` (`suyori-<name>-core`)** running distroless nonroot (`65532:65532`, `readOnlyRootFilesystem: true`, `allowPrivilegeEscalation: false`, `capabilities.drop: ["ALL"]`), read-only secret mounts under `/run/secrets/`, and the `suyori.io/config-sha256` pod template annotation for automatic rolling restarts.
- **`Service`s** separating public traffic (`suyori-<name>-public`, port `8080` only) from management/metrics traffic (`suyori-<name>-ops`, port `9090` only).
- **`NetworkPolicy` (`suyori-<name>-ops-isolation`)** isolating port `9090` strictly to pods labeled `app.kubernetes.io/component: ops-ui` or `app.kubernetes.io/component: monitoring`.

When `ha_mode: true`, compilation fails fast if any infrastructure subsystem selects an `in_memory` backend, and external `valkey`/`redis`/`nats` backends require an explicit `endpoint`. Validation failures are recorded on `SuyoriInstance.status` without overwriting running ConfigMaps.

## Usage

```bash
# Export all four apiextensions.k8s.io/v1 CRD manifests for cluster installation
suyori-operator crds | kubectl apply -f -

# Run the controller loop (uses in-cluster service account or KUBECONFIG)
suyori-operator run

# Optionally restrict watches to a single namespace
suyori-operator run --namespace suyori
```

## Development & Validation

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo-deny check
```

## Documentation & Contributing

- Architecture and operator guides: [`suyori-project/docs`](https://github.com/suyori-project/docs).
- Contracts and Draft 2020-12 JSON Schemas: [`suyori-project/contracts`](https://github.com/suyori-project/contracts).
- Contribution guidelines: [CONTRIBUTING.md](https://github.com/suyori-project/.github/blob/main/CONTRIBUTING.md).
