//! Namespaced, owner-guarded Server-Side Apply for Suyori API objects.

mod managed;
mod status;

use futures::StreamExt;
use k8s_openapi::api::{
    apps::v1::Deployment,
    autoscaling::v2::HorizontalPodAutoscaler,
    core::v1::{ConfigMap, Service},
    networking::v1::NetworkPolicy,
};
use kube::api::{Api, ListParams, Patch, PatchParams};
use kube::runtime::{
    controller::{Action, Controller},
    reflector::ObjectRef,
    watcher,
};
use kube::{Client, ResourceExt};
use serde_json::json;
use std::{
    future::Future,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

use crate::monitoring::Monitor;
use crate::{
    OperatorError, SuyoriCatalog, SuyoriInstance, SuyoriPlugin, SuyoriShelfLayout, SuyoriSmartView,
    compile_instance,
};
pub use managed::apply_compiled_resources;
pub use status::patch_instance_status;

/// Server-Side Apply field manager identity used by `suyori-operator`.
pub const FIELD_MANAGER: &str = "suyori-operator";
/// Default periodic requeue interval after a successful reconciliation.
pub const DEFAULT_REQUEUE_SUCCESS: Duration = Duration::from_secs(300);
/// Default retry backoff interval after a failed reconciliation.
pub const DEFAULT_REQUEUE_ERROR: Duration = Duration::from_secs(30);

/// Kubernetes finalizer attached before creating any child resource.
pub const FINALIZER: &str = "suyori.io/cleanup";

/// Context shared by the workers of one active leader.
#[derive(Clone)]
pub struct ReconcileContext {
    /// Connected Kubernetes API client.
    pub client: Client,
    monitor: Arc<Monitor>,
}

impl ReconcileContext {
    /// Construct a reconciliation context with independent metrics.
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            monitor: Arc::default(),
        }
    }
}

async fn finalize(
    api: &Api<SuyoriInstance>,
    instance: &SuyoriInstance,
    install: bool,
) -> Result<(), OperatorError> {
    let mut finalizers = instance.finalizers().to_vec();
    if install {
        finalizers.push(FINALIZER.into())
    } else {
        finalizers.retain(|f| f != FINALIZER)
    }
    // A merge patch is safe here only with optimistic concurrency and a UID
    // guard. Another controller may have changed its own finalizer meanwhile.
    let body = json!({"metadata":{
        "uid":instance.uid().ok_or(OperatorError::MissingIdentity)?,
        "resourceVersion":instance.resource_version().ok_or(OperatorError::MissingIdentity)?,
        "finalizers":finalizers
    }});
    api.patch(
        &instance.name_any(),
        &PatchParams::default(),
        &Patch::Merge(&body),
    )
    .await?;
    Ok(())
}

/// Reconcile one instance, preserving unrelated finalizers and existing
/// workload state when the desired configuration is invalid.
pub async fn reconcile(
    instance: Arc<SuyoriInstance>,
    ctx: Arc<ReconcileContext>,
) -> Result<Action, OperatorError> {
    let namespace = instance.namespace().ok_or(OperatorError::MissingIdentity)?;
    if instance.name_any().is_empty()
        || instance.uid().is_none()
        || instance.resource_version().is_none()
    {
        return Err(OperatorError::MissingIdentity);
    }
    let client = &ctx.client;
    let instances = Api::<SuyoriInstance>::namespaced(client.clone(), &namespace);
    let registered = instance.finalizers().iter().any(|f| f == FINALIZER);
    if instance.metadata.deletion_timestamp.is_some() {
        if !registered {
            return Ok(Action::await_change());
        }
        if !managed::clean(client, &namespace, &instance).await? {
            return Ok(Action::requeue(Duration::from_secs(2)));
        }
        finalize(&instances, &instance, false).await?;
        ctx.monitor.finalized.fetch_add(1, Relaxed);
        return Ok(Action::await_change());
    }
    if !registered {
        finalize(&instances, &instance, true).await?;
        return Ok(Action::await_change());
    }
    let list = ListParams::default();
    let plugins = Api::<SuyoriPlugin>::namespaced(client.clone(), &namespace);
    let catalogs = Api::<SuyoriCatalog>::namespaced(client.clone(), &namespace);
    let smart = Api::<SuyoriSmartView>::namespaced(client.clone(), &namespace);
    let shelves = Api::<SuyoriShelfLayout>::namespaced(client.clone(), &namespace);
    let (plugins, catalogs, smart, shelves) = tokio::try_join!(
        plugins.list(&list),
        catalogs.list(&list),
        smart.list(&list),
        shelves.list(&list)
    )?;
    let compiled = match compile_instance(
        &instance,
        &plugins.items,
        &catalogs.items,
        &smart.items,
        &shelves.items,
    ) {
        Ok(compiled) => compiled,
        Err(err) => {
            status::write(&instances, &instance, &status::invalid(&instance, &err)).await?;
            return Err(err);
        }
    };
    let deployment = match managed::synchronize(client, &namespace, &compiled).await {
        Ok(result) => result,
        Err(err @ OperatorError::OwnershipConflict) => {
            status::write(&instances, &instance, &status::invalid(&instance, &err)).await?;
            return Err(err);
        }
        Err(err) => return Err(err),
    };
    let observed = status::observed(&instance, deployment, compiled.config_sha256);
    status::write(&instances, &instance, &observed).await?;
    ctx.monitor.reconciled.fetch_add(1, Relaxed);
    Ok(Action::requeue(DEFAULT_REQUEUE_SUCCESS))
}

/// Requeue a failed attempt without copying user input or transport errors to logs.
#[must_use]
pub fn error_policy(
    instance: Arc<SuyoriInstance>,
    error: &OperatorError,
    ctx: Arc<ReconcileContext>,
) -> Action {
    ctx.monitor.failed.fetch_add(1, Relaxed);
    let delay = match error {
        OperatorError::Kube(kube::Error::Api(response)) if response.code == 409 => {
            Duration::from_secs(1)
        }
        _ => DEFAULT_REQUEUE_ERROR,
    };
    let reason = match error {
        OperatorError::Kube(kube::Error::Api(api)) => format!("HTTP {}", api.code),
        OperatorError::Kube(_) => "Kubernetes transport".into(),
        OperatorError::OwnershipConflict => "ownership conflict".into(),
        _ => "configuration rejected".into(),
    };
    tracing::warn!(instance=%instance.name_any(),reason,retry_seconds=delay.as_secs(),"reconciliation failed");
    Action::requeue(delay)
}

/// Run a namespaced controller under Kubernetes Lease election, using the
/// client's own namespace if none is supplied.
pub async fn run_controller<F>(
    client: Client,
    namespace: Option<&str>,
    shutdown: F,
) -> Result<(), OperatorError>
where
    F: Future<Output = ()> + Send,
{
    let namespace = namespace
        .unwrap_or_else(|| client.default_namespace())
        .to_owned();
    crate::election::supervise(client, &namespace, "operator", Arc::default(), shutdown).await
}

pub(crate) async fn active(client: Client, namespace: String, monitor: Arc<Monitor>) {
    let instances = Api::<SuyoriInstance>::namespaced(client.clone(), &namespace);
    let ctx = Arc::new(ReconcileContext {
        client: client.clone(),
        monitor: monitor.clone(),
    });
    let wc = watcher::Config::default();
    Controller::new(instances, wc.clone())
        .owns(
            Api::<ConfigMap>::namespaced(client.clone(), &namespace),
            wc.clone(),
        )
        .owns(
            Api::<Deployment>::namespaced(client.clone(), &namespace),
            wc.clone(),
        )
        .owns(
            Api::<Service>::namespaced(client.clone(), &namespace),
            wc.clone(),
        )
        .owns(
            Api::<NetworkPolicy>::namespaced(client.clone(), &namespace),
            wc.clone(),
        )
        .owns(
            Api::<HorizontalPodAutoscaler>::namespaced(client.clone(), &namespace),
            wc.clone(),
        )
        .watches(
            Api::<SuyoriPlugin>::namespaced(client.clone(), &namespace),
            wc.clone(),
            map_plugin_to_instance,
        )
        .watches(
            Api::<SuyoriCatalog>::namespaced(client.clone(), &namespace),
            wc.clone(),
            map_catalog_to_instance,
        )
        .watches(
            Api::<SuyoriSmartView>::namespaced(client.clone(), &namespace),
            wc.clone(),
            map_smart_view_to_instance,
        )
        .watches(
            Api::<SuyoriShelfLayout>::namespaced(client, &namespace),
            wc,
            map_shelf_layout_to_instance,
        )
        .run(reconcile, error_policy, ctx)
        .for_each(|res| {
            if matches!(
                res,
                Err(kube::runtime::controller::Error::QueueError(_)
                    | kube::runtime::controller::Error::RunnerError(_))
            ) {
                monitor.watch_errors.fetch_add(1, Relaxed);
                tracing::warn!("controller event stream error");
            }
            futures::future::ready(())
        })
        .await;
}

fn map_plugin_to_instance(plugin: SuyoriPlugin) -> Option<ObjectRef<SuyoriInstance>> {
    let ns = plugin.namespace()?;
    let target = plugin.spec.instance_ref.trim();
    if target.is_empty() {
        return None;
    }
    Some(ObjectRef::new(target).within(&ns))
}

fn map_catalog_to_instance(catalog: SuyoriCatalog) -> Option<ObjectRef<SuyoriInstance>> {
    let ns = catalog.namespace()?;
    let target = catalog.spec.instance_ref.trim();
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
