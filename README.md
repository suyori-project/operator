# Suyori Kubernetes Operator

The operator runs [Suyori Core](https://github.com/suyori-project/core) in one Kubernetes namespace. It compiles five `suyori.io/v1alpha1` resources into [schema-validated YAML](https://github.com/suyori-project/contracts/tree/main/schemas/v1) and reconciles the Core workload.

The API is **pre-alpha**. The [kind test](tests/kind/run.py) exercises the controller, Core and PostgreSQL on a single Kubernetes node. Plan separate testing for multi-node availability, network enforcement and production upgrades. See [issue #1](https://github.com/suyori-project/operator/issues/1) for the reconciliation audit.

## Install

Use a dedicated namespace, an existing PostgreSQL database and a network plugin that enforces NetworkPolicy including named ports. The published operator image targets Linux amd64. Install the [CRDs](config/crd) once per cluster and the [manager](config/manager) once per namespace.

The manager uses a namespaced Role with no Secret read permissions. Only trusted workload administrators should be able to edit Suyori resources. An instance author can choose a container image and mount Secret keys from the namespace.

From a checkout matching the operator image, set `CONTEXT` to your target Kubernetes context and `OPERATOR_DIGEST` to the published `sha256:…` digest. The following commands use a new namespace named `suyori` and pin the manager image with Kustomize.

```bash
set -euo pipefail
: "${CONTEXT:?Set the target context}" "${OPERATOR_DIGEST:?Set the operator digest}"
kubectl --context "$CONTEXT" apply --server-side -k config/crd
kubectl --context "$CONTEXT" create namespace suyori
overlay=$(mktemp -d)
cp -R config/manager "$overlay/manager"
cat > "$overlay/kustomization.yaml" <<EOF
apiVersion: kustomize.config.k8s.io/v1beta1
kind: Kustomization
namespace: suyori
resources: [manager]
images:
  - name: ghcr.io/suyori-project/operator
    digest: "$OPERATOR_DIGEST"
EOF
kubectl --context "$CONTEXT" apply --server-side -k "$overlay"
kubectl --context "$CONTEXT" -n suyori rollout status deployment/suyori-operator
```

## Configure Core

[The example instance](examples/instance.yaml) uses the digest-pinned default Core image, one replica, PostgreSQL coordination and TLS hostname verification. Provision two Secrets in `suyori` using your secret manager before applying it.

| Secret | Required keys | Purpose |
| --- | --- | --- |
| `database` | `dsn`, `ca.crt` | A PostgreSQL connection URI with the server certificate's hostname and the parameter `sslrootcert=/run/secrets/postgres/ca.crt`, plus its CA certificate |
| `security` | `token-kek`, `session-signing-key` | Independent persistent keys for Core. Preserve these across restarts and upgrades. |

Core runs its database migrations on startup. The example gives the container 100m CPU and 128 MiB of requested memory with limits of one CPU and 512 MiB. To change them, set both `spec.resources.requests` and `spec.resources.limits` using `cpu_millis` and `memory_mib`.

```bash
kubectl --context "$CONTEXT" -n suyori apply --server-side -f examples/instance.yaml
kubectl --context "$CONTEXT" -n suyori wait --timeout=240s \
  --for=jsonpath='{.status.phase}'=Ready suyoriinstance/example
kubectl --context "$CONTEXT" -n suyori get suyoriinstance/example
```

A `SuyoriInstance` name must be a DNS label of at most 42 characters. Optional resources reference it by `spec.instance_ref` in the same namespace.

- `SuyoriPlugin` registers an existing ConnectRPC plugin endpoint. Deploy plugin processes separately.
- `SuyoriCatalog` defines catalogs for `catalogs.yaml`.
- `SuyoriSmartView` defines views for `smart-views.yaml`.
- `SuyoriShelfLayout` defines shelf layouts and profile override policy for `shelves.yaml`.

Configure release filters and ordered preferences under `spec.ranking_profiles.<name>` on the instance. Use `discovery_cache_ttl_seconds: 0` to disable reuse. Each `indexer_budgets` key must match the `plugin_id` of an indexer on that instance. A disabled indexer can keep its budget. Remove its budget before deleting the registration.

Set `spec.media_relay` to deploy stateless `suyori-media-relay` pods alongside Core. Provide a digest-pinned `image`, `public_base_url` (for example `/media` or `https://media.example.org/media`), and `ticket_signing_secret_ref` naming a distinct Secret containing `ticket-signing-key` (and optionally `control-auth-token-key`). The operator exposes Core's isolated `RelayControlService` listener on `control_port` (default `9091`, restricted by `NetworkPolicy` to the instance's `media-relay` pods), projects only the referenced Secret keys read-only at `/run/secrets/media-relay`, and optionally creates an `autoscaling/v2` `HorizontalPodAutoscaler` when `spec.media_relay.autoscaling` is set.

Set a SmartView's `builtin` to `sequels_you_missed` for aired sequels of completed or fully watched entries in the same domain. The operator preserves the older `missed_sequels` and `sequels_missed` presets.

Use `file:///run/secrets/<secret-name>/<key>` for plugin `secret_files`, infrastructure `auth_file` and identity `scim_bearer_token_file`. For example, `file:///run/secrets/notifications/signing-key` mounts just the `signing-key` key from `notifications`. Only referenced keys are projected, read-only, into the Core container. The `postgres` and `security` directories and the two referenced Secrets are reserved. Keep credentials out of inline configuration, endpoints and plugin options. These fields appear in a ConfigMap.

## Operate and remove

Two operator replicas coordinate through the namespaced `suyori-operator` Lease. The holder runs the watches and stops reconciliation if a renewal fails. A standby must observe an unchanged occupied Lease for its duration (normally 15 seconds) before takeover. A graceful shutdown releases it earlier.

Check each operator pod on port 8081. `/healthz` tracks the election loop, `/readyz` requires recent Kubernetes access and works for a standby, and `/metrics` exposes Prometheus leadership, readiness, reconciliation, error and cleanup metrics. The monitoring policy admits pods labeled `app.kubernetes.io/component: monitoring` in the same namespace.

For the example, `suyori-example-public` exposes Core on 8080. The `suyori-example-ops` Service exposes 9090. Its ingress policy allows only same-namespace pods with the component label `ops-ui` or `monitoring`. Review other policies that could also grant ingress.

- A change to compiled configuration rolls the Core Deployment. Secret contents are outside the configuration hash. Plan an explicit Core restart for changes read at startup.
- Compare `status.observed_generation` with `metadata.generation` when checking a rollout. `Ready` requires the Deployment to have observed its current generation with all requested replicas updated, available and ready.
- `InvalidConfig` preserves the last compiled configuration. For schema errors, check `status.message` for the document and failing rule. Match that rule to the instance and its references. HA mode rejects in-memory backends.
- `OwnershipConflict` means a required object name is occupied by a different owner or an object is terminating.

Delete instances and wait for deletion **before** removing the manager or its Role. The `suyori.io/cleanup` finalizer waits for the owned Deployment to terminate, then removes the owned Services, ConfigMap and NetworkPolicy. The database, Secrets and separately submitted custom resources remain. Only uninstall cluster-wide CRDs after every namespace has finished cleanup.

## Verify a change

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
cargo run --locked -- crds | cmp - config/crd/suyori.io.yaml
python3 -B scripts/check_provider_agnosticism.py --self-test
python3 -B scripts/check_provider_agnosticism.py
python3 -B tests/kind/run.py
```

The cluster test needs Python 3, OpenSSL, Docker, kind and kubectl. It creates a dedicated cluster and temporary kubeconfig, builds the Dockerfile, checks CRD parity and tests PostgreSQL readiness, leader replacement, invalid configuration, resource repair and cleanup. To test a published image from the matching source revision, pass `--operator-image "ghcr.io/suyori-project/operator@$OPERATOR_DIGEST"`. To override the default Core image for this test, add `--core-image "ghcr.io/suyori-project/core@$CORE_DIGEST"`.

[Apache-2.0](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [Contributing](https://github.com/suyori-project/.github/blob/main/CONTRIBUTING.md)
