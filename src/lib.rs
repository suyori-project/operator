//! Suyori Kubernetes Operator (`suyori-operator`, licensed `Apache-2.0`).
//!
//! Compiles namespaced `suyori.io/v1alpha1` Custom Resource Definitions
//! ([`crds::SuyoriInstance`], [`crds::SuyoriPlugin`], [`crds::SuyoriCatalog`],
//! [`crds::SuyoriSmartView`], and [`crds::SuyoriShelfLayout`]) into Draft 2020-12 JSON
//! Schema–validated Suyori v1 YAML documents and hardened Kubernetes resources (`ConfigMap`,
//! nonroot distroless `Deployment`, separate public/ops `Service`s, and port-isolating
//! `NetworkPolicy`).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod compiler;
pub mod crds;
mod election;
pub mod error;
pub mod monitoring;
pub mod reconciler;
pub mod schema;

pub use compiler::{CompiledMediaRelayResources, CompiledResources, compile_instance};
pub use crds::{
    MediaRelayAutoscalingSpec, MediaRelayRevocationSpec, MediaRelaySecretRef, MediaRelaySpec,
    SuyoriCatalog, SuyoriCatalogSpec, SuyoriInstance, SuyoriInstanceSpec, SuyoriInstanceStatus,
    SuyoriPlugin, SuyoriPluginSpec, SuyoriShelfLayout, SuyoriShelfLayoutSpec, SuyoriSmartView,
    SuyoriSmartViewSpec, all_crds, render_crds_yaml,
};
pub use election::supervise;
pub use error::OperatorError;
pub use reconciler::{ReconcileContext, run_controller};
pub use schema::{SchemaKind, validate_json_value, validate_yaml_document};
