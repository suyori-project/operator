//! Kubernetes controller and Server-Side Apply reconciler for [`SuyoriInstance`] resources.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::api::core::v1::{ConfigMap, Service};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use kube::api::{Api, ListParams, Patch, PatchParams};
use kube::runtime::controller::{Action, Controller};
use kube::runtime::reflector::ObjectRef;
use kube::runtime::watcher;
use kube::{Client, Resource, ResourceExt};
use serde_json::json;

use crate::OperatorError;
use crate::compiler::{CompiledResources, compile_instance};
use crate::crds::{
    InstancePhase, SuyoriInstance, SuyoriInstanceStatus, SuyoriPlugin, SuyoriShelfLayout,
    SuyoriSmartView,
};

/// Server-Side Apply field manager identity used by `suyori-operator`.
pub const FIELD_MANAGER: &str = "suyori-operator";
/// Default periodic requeue interval after a successful reconciliation.
pub const DEFAULT_REQUEUE_SUCCESS: Duration = Duration::from_secs(300);
/// Default retry backoff interval after a failed reconciliation.
pub const DEFAULT_REQUEUE_ERROR: Duration = Duration::from_secs(30);

/// Shared state passed to each [`reconcile`] invocation.
#[derive(Clone)]
pub struct ReconcileContext {
    /// Connected Kubernetes API client.
    pub client: Client,
}

impl ReconcileContext {
    /// Create a new controller context backed by `client`.
    #[must_use]
    pub const fn new(client: Client) -> Self {
        Self { client }
    }
}

/// Reconcile a single [`SuyoriInstance`] using Server-Side Apply and status subresource patching.
pub async fn reconcile(
    instance: Arc<SuyoriInstance>,
    ctx: Arc<ReconcileContext>,
) -> Result<Action, OperatorError> {
    let name = instance.name_any();
    if name.trim().is_empty() {
        return Err(OperatorError::InvalidInstance(
            "SuyoriInstance missing metadata.name".to_owned(),
        ));
    }
    let namespace = instance.namespace().ok_or_else(|| {
        OperatorError::InvalidInstance(format!(
            "SuyoriInstance `{name}` is missing metadata.namespace"
        ))
    })?;

    let client = ctx.client.clone();
    let instances_api: Api<SuyoriInstance> = Api::namespaced(client.clone(), &namespace);
    let plugins_api: Api<SuyoriPlugin> = Api::namespaced(client.clone(), &namespace);
    let smart_views_api: Api<SuyoriSmartView> = Api::namespaced(client.clone(), &namespace);
    let shelf_layouts_api: Api<SuyoriShelfLayout> = Api::namespaced(client.clone(), &namespace);

    let list_params = ListParams::default();
    let plugins = plugins_api.list(&list_params).await?.items;
    let smart_views = smart_views_api.list(&list_params).await?.items;
    let shelf_layouts = shelf_layouts_api.list(&list_params).await?.items;

    let compiled = match compile_instance(&instance, &plugins, &smart_views, &shelf_layouts) {
        Ok(compiled) => compiled,
        Err(err) => {
            tracing::warn!(
                instance = %name,
                namespace = %namespace,
                error = %err,
                "failed compiling SuyoriInstance resources"
            );
            let failed_status = SuyoriInstanceStatus {
                ready_replicas: 0,
                config_sha256: None,
                phase: InstancePhase::InvalidConfig,
                message: Some(err.to_string()),
            };
            if let Err(status_err) =
                patch_instance_status(&instances_api, &name, &failed_status).await
            {
                tracing::warn!(
                    instance = %name,
                    namespace = %namespace,
                    error = %status_err,
                    "failed updating SuyoriInstance error status"
                );
            }
            return Err(err);
        }
    };

    let ready_replicas = apply_compiled_resources(&client, &namespace, &compiled).await?;
    let desired = instance.spec.replicas;
    let phase = if desired == 0 || ready_replicas >= desired {
        InstancePhase::Ready
    } else if ready_replicas > 0 {
        InstancePhase::Degraded
    } else {
        InstancePhase::Pending
    };

    let status = SuyoriInstanceStatus {
        ready_replicas,
        config_sha256: Some(compiled.config_sha256.clone()),
        phase,
        message: Some(format!(
            "reconciled ({ready_replicas}/{desired} replicas ready)"
        )),
    };
    patch_instance_status(&instances_api, &name, &status).await?;

    tracing::info!(
        instance = %name,
        namespace = %namespace,
        phase = %phase,
        ready_replicas,
        desired_replicas = desired,
        config_sha256 = %compiled.config_sha256,
        "reconciled SuyoriInstance"
    );

    Ok(Action::requeue(DEFAULT_REQUEUE_SUCCESS))
}

/// Apply all compiled Kubernetes resources for a [`SuyoriInstance`] via Server-Side Apply.
///
/// Returns the observed `status.ready_replicas` from the applied `Deployment`.
pub async fn apply_compiled_resources(
    client: &Client,
    namespace: &str,
    compiled: &CompiledResources,
) -> Result<i32, OperatorError> {
    let apply_params = PatchParams::apply(FIELD_MANAGER).force();

    let cm_api: Api<ConfigMap> = Api::namespaced(client.clone(), namespace);
    let cm_name = resource_name(&compiled.config_map, "ConfigMap")?;
    cm_api
        .patch(&cm_name, &apply_params, &Patch::Apply(&compiled.config_map))
        .await?;

    let deploy_api: Api<Deployment> = Api::namespaced(client.clone(), namespace);
    let deploy_name = resource_name(&compiled.deployment, "Deployment")?;
    let applied_deploy = deploy_api
        .patch(
            &deploy_name,
            &apply_params,
            &Patch::Apply(&compiled.deployment),
        )
        .await?;

    let svc_api: Api<Service> = Api::namespaced(client.clone(), namespace);
    let public_svc_name = resource_name(&compiled.public_service, "Service")?;
    svc_api
        .patch(
            &public_svc_name,
            &apply_params,
            &Patch::Apply(&compiled.public_service),
        )
        .await?;

    let ops_svc_name = resource_name(&compiled.ops_service, "Service")?;
    svc_api
        .patch(
            &ops_svc_name,
            &apply_params,
            &Patch::Apply(&compiled.ops_service),
        )
        .await?;

    let np_api: Api<NetworkPolicy> = Api::namespaced(client.clone(), namespace);
    let np_name = resource_name(&compiled.network_policy, "NetworkPolicy")?;
    np_api
        .patch(
            &np_name,
            &apply_params,
            &Patch::Apply(&compiled.network_policy),
        )
        .await?;

    let ready_replicas = applied_deploy
        .status
        .and_then(|s| s.ready_replicas)
        .unwrap_or(0);
    Ok(ready_replicas)
}

/// Patch the `/status` subresource of a [`SuyoriInstance`] via Server-Side Apply.
pub async fn patch_instance_status(
    api: &Api<SuyoriInstance>,
    name: &str,
    status: &SuyoriInstanceStatus,
) -> Result<(), OperatorError> {
    let patch_body = json!({
        "apiVersion": SuyoriInstance::api_version(&()),
        "kind": SuyoriInstance::kind(&()),
        "status": status,
    });
    let params = PatchParams::apply(FIELD_MANAGER).force();
    api.patch_status(name, &params, &Patch::Apply(&patch_body))
        .await?;
    Ok(())
}

/// Default controller error backoff policy.
#[must_use]
pub fn error_policy(
    instance: Arc<SuyoriInstance>,
    error: &OperatorError,
    _ctx: Arc<ReconcileContext>,
) -> Action {
    tracing::warn!(
        instance = %instance.name_any(),
        namespace = instance.namespace().as_deref().unwrap_or("<none>"),
        error = %error,
        retry_seconds = DEFAULT_REQUEUE_ERROR.as_secs(),
        "reconcile failed; scheduling retry"
    );
    Action::requeue(DEFAULT_REQUEUE_ERROR)
}

/// Run the `kube::runtime::Controller` loop until `shutdown` resolves.
///
/// When `namespace` is `Some`, watches are restricted to that namespace; otherwise all
/// namespaces are watched.
pub async fn run_controller<F>(client: Client, namespace: Option<&str>, shutdown: F)
where
    F: Future<Output = ()> + Send + Sync + 'static,
{
    let instances: Api<SuyoriInstance> = scoped_api(client.clone(), namespace);
    let config_maps: Api<ConfigMap> = scoped_api(client.clone(), namespace);
    let deployments: Api<Deployment> = scoped_api(client.clone(), namespace);
    let services: Api<Service> = scoped_api(client.clone(), namespace);
    let network_policies: Api<NetworkPolicy> = scoped_api(client.clone(), namespace);
    let plugins: Api<SuyoriPlugin> = scoped_api(client.clone(), namespace);
    let smart_views: Api<SuyoriSmartView> = scoped_api(client.clone(), namespace);
    let shelf_layouts: Api<SuyoriShelfLayout> = scoped_api(client.clone(), namespace);

    let ctx = Arc::new(ReconcileContext::new(client));
    let wc = watcher::Config::default();

    Controller::new(instances, wc.clone())
        .owns(config_maps, wc.clone())
        .owns(deployments, wc.clone())
        .owns(services, wc.clone())
        .owns(network_policies, wc.clone())
        .watches(plugins, wc.clone(), map_plugin_to_instance)
        .watches(smart_views, wc.clone(), map_smart_view_to_instance)
        .watches(shelf_layouts, wc, map_shelf_layout_to_instance)
        .graceful_shutdown_on(shutdown)
        .run(reconcile, error_policy, ctx)
        .for_each(|res| async move {
            match res {
                Ok((obj_ref, _action)) => {
                    tracing::debug!(
                        instance = %obj_ref.name,
                        namespace = obj_ref.namespace.as_deref().unwrap_or("<none>"),
                        "controller reconciliation cycle completed"
                    );
                }
                Err(err) => {
                    tracing::warn!(error = %err, "controller event stream error");
                }
            }
        })
        .await;
}

fn scoped_api<K>(client: Client, namespace: Option<&str>) -> Api<K>
where
    K: Resource<Scope = k8s_openapi::NamespaceResourceScope>,
    <K as Resource>::DynamicType: Default,
{
    match namespace {
        Some(ns) => Api::namespaced(client, ns),
        None => Api::all(client),
    }
}

fn map_plugin_to_instance(plugin: SuyoriPlugin) -> Option<ObjectRef<SuyoriInstance>> {
    let ns = plugin.namespace()?;
    let target = plugin.spec.instance_ref.trim();
    if target.is_empty() {
        return None;
    }
    Some(ObjectRef::new(target).within(&ns))
}

fn map_smart_view_to_instance(sv: SuyoriSmartView) -> Option<ObjectRef<SuyoriInstance>> {
    let ns = sv.namespace()?;
    let target = sv.spec.instance_ref.trim();
    if target.is_empty() {
        return None;
    }
    Some(ObjectRef::new(target).within(&ns))
}

fn map_shelf_layout_to_instance(sl: SuyoriShelfLayout) -> Option<ObjectRef<SuyoriInstance>> {
    let ns = sl.namespace()?;
    let target = sl.spec.instance_ref.trim();
    if target.is_empty() {
        return None;
    }
    Some(ObjectRef::new(target).within(&ns))
}

fn resource_name<K: Resource>(resource: &K, kind: &str) -> Result<String, OperatorError> {
    resource
        .meta()
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .ok_or_else(|| OperatorError::InvalidInstance(format!("compiled {kind} missing name")))
}
