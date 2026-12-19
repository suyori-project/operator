//! Kubernetes Custom Resource Definitions (`suyori.io/v1alpha1`) for declarative Suyori management.
//!
//! Defines the four namespaced CRDs reconciled by `suyori-operator`:
//! - [`SuyoriInstance`]: Core server deployment, HA infrastructure, secret mounts, and domain policies.
//! - [`SuyoriPlugin`]: Out-of-process ConnectRPC plugin registration attached to a `SuyoriInstance`.
//! - [`SuyoriSmartView`]: Declarative SmartView predicate AST definitions compiled to `smart-views.yaml`.
//! - [`SuyoriShelfLayout`]: Declarative presentation shelf layouts compiled to `shelves.yaml`.

mod instance;
mod plugin;
mod policies;
mod shelf_layout;
mod smart_view;

pub use instance::*;
pub use plugin::*;
pub use policies::*;
pub use shelf_layout::*;
pub use smart_view::*;

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::CustomResourceExt;

use crate::OperatorError;

/// Return all four generated `apiextensions.k8s.io/v1` `CustomResourceDefinition` objects.
#[must_use]
pub fn all_crds() -> Vec<CustomResourceDefinition> {
    vec![
        SuyoriInstance::crd(),
        SuyoriPlugin::crd(),
        SuyoriSmartView::crd(),
        SuyoriShelfLayout::crd(),
    ]
}

/// Render all four Kubernetes CRD manifests as a multi-document YAML stream.
pub fn render_crds_yaml() -> Result<String, OperatorError> {
    let crds = all_crds();
    let mut rendered = Vec::with_capacity(crds.len());
    for crd in &crds {
        rendered.push(serde_norway::to_string(crd)?);
    }
    Ok(rendered.join("---\n"))
}
