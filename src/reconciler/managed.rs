//! Guard ownership before mutations. Use create for first acquisition and
//! resourceVersion-checked Server-Side Apply for subsequent updates.

use k8s_openapi::api::{
    apps::v1::Deployment,
    core::v1::{ConfigMap, Service},
    networking::v1::NetworkPolicy,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{Api, DeleteParams, Patch, PatchParams, PostParams, Preconditions};
use kube::{Client, Resource, ResourceExt};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::fmt::Debug;

use super::FIELD_MANAGER;
use crate::{CompiledResources, OperatorError, SuyoriInstance};

fn controller(meta: &ObjectMeta) -> Option<&OwnerReference> {
    meta.owner_references
        .as_ref()?
        .iter()
        .find(|owner| owner.controller == Some(true))
}

fn controlled_by(meta: &ObjectMeta, owner: &OwnerReference) -> bool {
    controller(meta).is_some_and(|r| {
        r.uid == owner.uid
            && r.name == owner.name
            && r.kind == owner.kind
            && r.api_version == owner.api_version
    })
}

async fn apply<K>(client: &Client, namespace: &str, desired: &K) -> Result<K, OperatorError>
where
    K: Resource<DynamicType = (), Scope = k8s_openapi::NamespaceResourceScope>
        + Clone
        + Debug
        + Serialize
        + DeserializeOwned,
{
    let name = desired
        .meta()
        .name
        .as_deref()
        .ok_or(OperatorError::MissingIdentity)?;
    let owner = controller(desired.meta()).ok_or(OperatorError::MissingIdentity)?;
    let api = Api::<K>::namespaced(client.clone(), namespace);
    let mut current = match api.get_metadata_opt(name).await? {
        Some(obj) => obj.metadata,
        None => {
            // A POST cannot overwrite a resource created between GET and create.
            let params = PostParams {
                field_manager: Some(FIELD_MANAGER.into()),
                ..Default::default()
            };
            api.create(&params, desired).await?.meta().clone()
        }
    };
    if !controlled_by(&current, owner) || current.deletion_timestamp.is_some() {
        return Err(OperatorError::OwnershipConflict);
    }
    // Kubernetes distinguishes Update and Apply even for the same manager.
    // Transfer only our initial POST field set, otherwise removed ports, mounts
    // and configuration keys remain owned by Update and survive later applies.
    // A conflict safely retries this small migration on the next reconciliation.
    if let Some(index) = current.managed_fields.iter().flatten().position(|entry| {
        entry.manager.as_deref() == Some(FIELD_MANAGER)
            && entry.operation.as_deref() == Some("Update")
            && entry.subresource.as_deref().unwrap_or_default().is_empty()
    }) {
        let operations = serde_json::from_value(json!([
            {"op":"test","path":"/metadata/uid","value":current.uid.as_ref().ok_or(OperatorError::MissingIdentity)?},
            {"op":"test","path":"/metadata/resourceVersion","value":current.resource_version.as_ref().ok_or(OperatorError::MissingIdentity)?},
            {"op":"replace","path":format!("/metadata/managedFields/{index}/operation"),"value":"Apply"}
        ]))?;
        current = api
            .patch_metadata(
                name,
                &PatchParams::default(),
                &Patch::<()>::Json(operations),
            )
            .await?
            .metadata;
    }
    let mut guarded = desired.clone();
    guarded.meta_mut().uid = Some(current.uid.ok_or(OperatorError::MissingIdentity)?);
    guarded.meta_mut().resource_version = Some(
        current
            .resource_version
            .ok_or(OperatorError::MissingIdentity)?,
    );
    let params = PatchParams::apply(FIELD_MANAGER).force();
    Ok(api.patch(name, &params, &Patch::Apply(&guarded)).await?)
}

pub(super) async fn synchronize(
    client: &Client,
    namespace: &str,
    compiled: &CompiledResources,
) -> Result<Deployment, OperatorError> {
    // Establish isolation before any pod can start or become reachable.
    apply(client, namespace, &compiled.network_policy).await?;
    apply(client, namespace, &compiled.config_map).await?;
    apply(client, namespace, &compiled.public_service).await?;
    apply(client, namespace, &compiled.ops_service).await?;
    apply(client, namespace, &compiled.deployment).await
}

/// Idempotently acquire or update a compiled workload. Only objects with the
/// matching controller UID and API identity are eligible for forced apply.
pub async fn apply_compiled_resources(
    client: &Client,
    namespace: &str,
    compiled: &CompiledResources,
) -> Result<i32, OperatorError> {
    Ok(synchronize(client, namespace, compiled)
        .await?
        .status
        .and_then(|s| s.ready_replicas)
        .unwrap_or_default())
}

async fn delete<K>(
    client: &Client,
    namespace: &str,
    name: &str,
    owner: &OwnerReference,
    foreground: bool,
) -> Result<bool, OperatorError>
where
    K: Resource<DynamicType = (), Scope = k8s_openapi::NamespaceResourceScope>
        + Clone
        + Debug
        + DeserializeOwned,
{
    let api = Api::<K>::namespaced(client.clone(), namespace);
    let Some(current) = api.get_metadata_opt(name).await? else {
        return Ok(true);
    };
    if !controlled_by(&current.metadata, owner) {
        return Ok(true);
    }
    if current.metadata.deletion_timestamp.is_some() {
        return Ok(false);
    }
    let mut params = if foreground {
        DeleteParams::foreground()
    } else {
        DeleteParams::background()
    };
    params.preconditions = Some(Preconditions {
        uid: Some(current.uid().ok_or(OperatorError::MissingIdentity)?),
        resource_version: Some(
            current
                .resource_version()
                .ok_or(OperatorError::MissingIdentity)?,
        ),
    });
    match api.delete(name, &params).await {
        Ok(_) => Ok(false),
        Err(kube::Error::Api(err)) if err.code == 404 => Ok(true),
        Err(err) => Err(err.into()),
    }
}

pub(super) async fn clean(
    client: &Client,
    namespace: &str,
    instance: &SuyoriInstance,
) -> Result<bool, OperatorError> {
    let owner = instance
        .controller_owner_ref(&())
        .ok_or(OperatorError::MissingIdentity)?;
    let base = format!("suyori-{}", owner.name);
    // Keep ops isolation and configuration in place until all pods are gone.
    if !delete::<Deployment>(client, namespace, &format!("{base}-core"), &owner, true).await? {
        return Ok(false);
    }
    let mut done =
        delete::<Service>(client, namespace, &format!("{base}-public"), &owner, false).await?;
    done &= delete::<Service>(client, namespace, &format!("{base}-ops"), &owner, false).await?;
    done &=
        delete::<ConfigMap>(client, namespace, &format!("{base}-config"), &owner, false).await?;
    done &= delete::<NetworkPolicy>(
        client,
        namespace,
        &format!("{base}-ops-isolation"),
        &owner,
        false,
    )
    .await?;
    Ok(done)
}
