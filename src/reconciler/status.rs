//! Reflect the observed rollout, without copying potentially sensitive input values to status.

use k8s_openapi::api::apps::v1::Deployment;
use kube::api::{Api, Patch, PatchParams};
use kube::{Resource, ResourceExt};
use serde_json::json;

use super::FIELD_MANAGER;
use crate::OperatorError;
use crate::crds::{InstancePhase, SuyoriInstance, SuyoriInstanceStatus};

pub(super) fn observed(
    instance: &SuyoriInstance,
    deployment: Deployment,
    hash: String,
) -> SuyoriInstanceStatus {
    let desired = instance.spec.replicas;
    let generation = deployment.metadata.generation;
    let status = deployment.status.unwrap_or_default();
    let ready = status.ready_replicas.unwrap_or_default();
    let rolled_out = generation.is_some()
        && status.observed_generation == generation
        && status.replicas.unwrap_or_default() == desired
        && status.updated_replicas.unwrap_or_default() == desired
        && status.available_replicas.unwrap_or_default() == desired
        && ready == desired;
    let phase = if rolled_out {
        InstancePhase::Ready
    } else if ready > 0 {
        InstancePhase::Degraded
    } else {
        InstancePhase::Pending
    };
    SuyoriInstanceStatus {
        ready_replicas: ready,
        observed_generation: instance.metadata.generation,
        config_sha256: Some(hash),
        phase,
        message: Some(format!("reconciled ({ready}/{desired} replicas ready)")),
    }
}

pub(super) fn invalid(instance: &SuyoriInstance, error: &OperatorError) -> SuyoriInstanceStatus {
    let phase = if matches!(error, OperatorError::OwnershipConflict) {
        InstancePhase::OwnershipConflict
    } else {
        InstancePhase::InvalidConfig
    };
    SuyoriInstanceStatus {
        phase,
        message: Some(rejection_message(error)),
        observed_generation: instance.metadata.generation,
        config_sha256: instance
            .status
            .as_ref()
            .and_then(|s| s.config_sha256.clone()),
        ready_replicas: instance
            .status
            .as_ref()
            .map(|s| s.ready_replicas)
            .unwrap_or_default(),
    }
}

fn rejection_message(error: &OperatorError) -> String {
    let reason = match error {
        OperatorError::OwnershipConflict => {
            "A managed resource name is already in use by a different owner or terminating"
        }
        OperatorError::HaTopologyViolation { .. } => {
            "Invalid HA topology, duplicate identifier or conflicting layout"
        }
        OperatorError::SchemaValidationFailed { document, errors } => {
            // The validator reports only paths in the embedded schema. Limit
            // status to the first failing rule even for very large profiles.
            if let Some(rule) = errors.first() {
                return format!("{document} {rule}");
            }
            "The compiled document violates its Suyori v1 schema"
        }
        OperatorError::InvalidPorts { .. } => {
            "The public and ops ports must be distinct and nonzero"
        }
        OperatorError::InvalidReplicas(_) => "The replica count cannot be negative",
        OperatorError::InvalidInstance(reason) => reason.as_str(),
        _ => "Unable to compile the requested configuration",
    };
    reason.to_owned()
}

pub(super) async fn write(
    api: &Api<SuyoriInstance>,
    instance: &SuyoriInstance,
    status: &SuyoriInstanceStatus,
) -> Result<(), OperatorError> {
    if instance.status.as_ref() == Some(status) {
        return Ok(());
    }
    let name = instance.name_any();
    let body = json!({
        "apiVersion":SuyoriInstance::api_version(&()),"kind":SuyoriInstance::kind(&()),
        "metadata":{"name":name,"namespace":instance.namespace(),"uid":instance.uid().ok_or(OperatorError::MissingIdentity)?,
                    "resourceVersion":instance.resource_version().ok_or(OperatorError::MissingIdentity)?},
        "status":status
    });
    api.patch_status(
        &name,
        &PatchParams::apply(FIELD_MANAGER).force(),
        &Patch::Apply(&body),
    )
    .await?;
    Ok(())
}

/// Update an existing instance status with UID and resourceVersion guards.
pub async fn patch_instance_status(
    api: &Api<SuyoriInstance>,
    name: &str,
    status: &SuyoriInstanceStatus,
) -> Result<(), OperatorError> {
    let instance = api.get(name).await?;
    write(api, &instance, status).await
}
