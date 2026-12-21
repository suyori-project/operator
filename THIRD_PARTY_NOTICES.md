# Third-party notices

`suyori-project/operator` is licensed under `Apache-2.0`. The four embedded Draft 2020-12 schemas in `schemas/v1/` match [Suyori contracts revision 1da58f6](https://github.com/suyori-project/contracts/tree/1da58f62462708196bfebe18868fb7ef7be78227/schemas/v1) (MIT OR Apache-2.0).

The lockfile records exact dependency versions. Direct Rust dependencies are licensed as follows.

| Packages | License |
| --- | --- |
| `kube`, `k8s-openapi` | Apache-2.0 |
| `clap`, `futures`, `serde`, `serde_json`, `serde_norway`, `sha2`, `thiserror`, `uuid` | MIT OR Apache-2.0 |
| `axum`, `jsonschema`, `schemars`, `tokio`, `tracing`, `tracing-subscriber` | MIT |

The runtime image uses [Distroless](https://github.com/GoogleContainerTools/distroless). The cluster test uses [kind](https://github.com/kubernetes-sigs/kind) and [kubectl](https://github.com/kubernetes/kubectl) (Apache-2.0), [PostgreSQL](https://www.postgresql.org/about/licence/) and Suyori Core as independent workloads. Those workloads and the test tooling are excluded from the operator image.
