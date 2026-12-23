//! Pure declarative compiler translating Suyori CRDs into validated YAML configurations
//! and hardened Kubernetes manifests.

mod config;
mod deployment;
mod media_relay;
mod mounts;
mod network;
mod presentation;
mod validation;

pub use media_relay::CompiledMediaRelayResources;

use crate::{
    OperatorError, SuyoriCatalog, SuyoriInstance, SuyoriPlugin, SuyoriShelfLayout, SuyoriSmartView,
};
use config::compile_server_config;
use deployment::build_deployment;
use k8s_openapi::api::{
    apps::v1::Deployment,
    core::v1::{ConfigMap, Service},
    networking::v1::NetworkPolicy,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::Resource;
use media_relay::build_media_relay_resources;
use network::{build_network_policy, build_ops_service, build_public_service};
use presentation::{compile_catalogs, compile_shelf_layouts, compile_smart_views};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use validation::validate_instance_basics;

/// Annotation key storing the deterministic SHA-256 digest of compiled ConfigMap data.
pub const CONFIG_SHA256_ANNOTATION: &str = "suyori.io/config-sha256";
/// Nonroot distroless UID/GID used for `suyori-core` and `suyori-media-relay` containers.
pub const DISTROLESS_NONROOT_UID: i64 = 65532;
/// Standard ConfigMap mount path inside `suyori-core` containers.
pub const CONFIG_MOUNT_PATH: &str = "/etc/suyori";
/// Standard PostgreSQL secret mount path inside `suyori-core` containers.
pub const POSTGRES_SECRET_MOUNT_PATH: &str = "/run/secrets/postgres";
/// Standard security secret mount path inside `suyori-core` containers.
pub const SECURITY_SECRET_MOUNT_PATH: &str = "/run/secrets/security";
/// Standard `media-relay` shared secret mount path inside `core` and `media-relay` containers.
pub const MEDIA_RELAY_SECRET_MOUNT_PATH: &str = "/run/secrets/media-relay";

/// Output of the pure declarative compiler for a single [`SuyoriInstance`].
#[derive(Debug, Clone)]
pub struct CompiledResources {
    /// Compiled and schema-validated `ServerConfig` YAML (`config.yaml`).
    pub config_yaml: String,
    /// Optional compiled and schema-validated `CatalogBundle` YAML (`catalogs.yaml`).
    pub catalogs_yaml: Option<String>,
    /// Optional compiled and schema-validated `SmartViewBundle` YAML (`smart-views.yaml`).
    pub smart_views_yaml: Option<String>,
    /// Optional compiled and schema-validated `ShelfBundle` YAML (`shelves.yaml`).
    pub shelves_yaml: Option<String>,
    /// Deterministic lowercase hex SHA-256 hash over the compiled ConfigMap payload.
    pub config_sha256: String,
    /// Managed Kubernetes `ConfigMap` (`suyori-<name>-config`).
    pub config_map: ConfigMap,
    /// Managed hardened Kubernetes `Deployment` (`suyori-<name>-core`).
    pub deployment: Deployment,
    /// Public API `Service` (`suyori-<name>-public`, exposing `public_port` only).
    pub public_service: Service,
    /// Isolated management `Service` (`suyori-<name>-ops`, exposing `ops_port` only).
    pub ops_service: Service,
    /// Ingress `NetworkPolicy` isolating `ops_port` strictly to `ops-ui` and `monitoring` pods.
    pub network_policy: NetworkPolicy,
    /// Optional managed `media-relay` workload resources when `spec.media_relay` is configured.
    pub media_relay: Option<CompiledMediaRelayResources>,
}

/// Compile a [`SuyoriInstance`] and its dependent CRDs into schema-validated YAML configs
/// and hardened Kubernetes manifests.
pub fn compile_instance(
    instance: &SuyoriInstance,
    plugins: &[SuyoriPlugin],
    catalogs: &[SuyoriCatalog],
    smart_views: &[SuyoriSmartView],
    shelf_layouts: &[SuyoriShelfLayout],
) -> Result<CompiledResources, OperatorError> {
    let instance_name = validate_instance_basics(instance)?;
    let namespace = instance.metadata.namespace.clone();
    let owner_refs = instance
        .controller_owner_ref(&())
        .into_iter()
        .collect::<Vec<OwnerReference>>();

    let mut matched_plugins: Vec<&SuyoriPlugin> = plugins
        .iter()
        .filter(|plugin| {
            plugin.spec.instance_ref == instance_name
                && plugin.metadata.namespace == namespace
                && plugin.metadata.deletion_timestamp.is_none()
        })
        .collect();
    matched_plugins.sort_by(|a, b| {
        (
            a.spec.plugin_id.as_str(),
            a.metadata.name.as_deref().unwrap_or(""),
        )
            .cmp(&(
                b.spec.plugin_id.as_str(),
                b.metadata.name.as_deref().unwrap_or(""),
            ))
    });

    let mut matched_catalogs: Vec<&SuyoriCatalog> = catalogs
        .iter()
        .filter(|cat| {
            cat.spec.instance_ref == instance_name
                && cat.metadata.namespace == namespace
                && cat.metadata.deletion_timestamp.is_none()
        })
        .collect();
    matched_catalogs.sort_by(|a, b| {
        a.metadata
            .name
            .as_deref()
            .unwrap_or("")
            .cmp(b.metadata.name.as_deref().unwrap_or(""))
    });

    let mut matched_smart_views: Vec<&SuyoriSmartView> = smart_views
        .iter()
        .filter(|sv| {
            sv.spec.instance_ref == instance_name
                && sv.metadata.namespace == namespace
                && sv.metadata.deletion_timestamp.is_none()
        })
        .collect();
    matched_smart_views.sort_by(|a, b| {
        a.metadata
            .name
            .as_deref()
            .unwrap_or("")
            .cmp(b.metadata.name.as_deref().unwrap_or(""))
    });

    let mut matched_shelf_layouts: Vec<&SuyoriShelfLayout> = shelf_layouts
        .iter()
        .filter(|sl| {
            sl.spec.instance_ref == instance_name
                && sl.metadata.namespace == namespace
                && sl.metadata.deletion_timestamp.is_none()
        })
        .collect();
    matched_shelf_layouts.sort_by(|a, b| {
        a.metadata
            .name
            .as_deref()
            .unwrap_or("")
            .cmp(b.metadata.name.as_deref().unwrap_or(""))
    });

    let catalogs_yaml = compile_catalogs(&matched_catalogs)?;
    let smart_views_yaml = compile_smart_views(&matched_smart_views)?;
    let shelves_yaml = compile_shelf_layouts(&matched_shelf_layouts)?;

    let config_yaml = compile_server_config(
        instance,
        &matched_plugins,
        catalogs_yaml.is_some(),
        smart_views_yaml.is_some(),
        shelves_yaml.is_some(),
    )?;

    let mut cm_data = BTreeMap::new();
    cm_data.insert("config.yaml".to_owned(), config_yaml.clone());
    if let Some(ref cat) = catalogs_yaml {
        cm_data.insert("catalogs.yaml".to_owned(), cat.clone());
    }
    if let Some(ref sv) = smart_views_yaml {
        cm_data.insert("smart-views.yaml".to_owned(), sv.clone());
    }
    if let Some(ref sh) = shelves_yaml {
        cm_data.insert("shelves.yaml".to_owned(), sh.clone());
    }

    let config_sha256 = compute_config_sha256(&cm_data);

    let config_map = build_config_map(
        instance_name,
        namespace.as_deref(),
        &owner_refs,
        cm_data,
        &config_sha256,
    );
    let deployment = build_deployment(
        instance,
        instance_name,
        namespace.as_deref(),
        &owner_refs,
        &config_sha256,
        &matched_plugins,
    )?;
    let public_service = build_public_service(
        instance_name,
        namespace.as_deref(),
        &owner_refs,
        instance.spec.public_port,
    );
    let ops_service = build_ops_service(
        instance_name,
        namespace.as_deref(),
        &owner_refs,
        instance.spec.ops_port,
    );
    let network_policy = build_network_policy(
        instance_name,
        namespace.as_deref(),
        &owner_refs,
        instance.spec.media_relay.is_some(),
    );
    let media_relay = match instance.spec.media_relay.as_ref() {
        Some(relay) => Some(build_media_relay_resources(
            instance_name,
            namespace.as_deref(),
            &owner_refs,
            &config_sha256,
            relay,
        )?),
        None => None,
    };

    Ok(CompiledResources {
        config_yaml,
        catalogs_yaml,
        smart_views_yaml,
        shelves_yaml,
        config_sha256,
        config_map,
        deployment,
        public_service,
        ops_service,
        network_policy,
        media_relay,
    })
}

fn compute_config_sha256(data: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    for (key, value) in data {
        hasher.update((key.len() as u64).to_be_bytes());
        hasher.update(key.as_bytes());
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value.as_bytes());
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn core_selector_labels(instance_name: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("app.kubernetes.io/component".to_owned(), "core".to_owned()),
        (
            "app.kubernetes.io/instance".to_owned(),
            instance_name.to_owned(),
        ),
        (
            "app.kubernetes.io/name".to_owned(),
            "suyori-core".to_owned(),
        ),
    ])
}

fn media_relay_selector_labels(instance_name: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "app.kubernetes.io/component".to_owned(),
            "media-relay".to_owned(),
        ),
        (
            "app.kubernetes.io/instance".to_owned(),
            instance_name.to_owned(),
        ),
        (
            "app.kubernetes.io/name".to_owned(),
            "suyori-media-relay".to_owned(),
        ),
    ])
}

fn common_labels(instance_name: &str, component: &str) -> BTreeMap<String, String> {
    common_labels_for(instance_name, component, "suyori-core")
}

fn common_labels_for(
    instance_name: &str,
    component: &str,
    app_name: &str,
) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "app.kubernetes.io/component".to_owned(),
            component.to_owned(),
        ),
        (
            "app.kubernetes.io/instance".to_owned(),
            instance_name.to_owned(),
        ),
        (
            "app.kubernetes.io/managed-by".to_owned(),
            "suyori-operator".to_owned(),
        ),
        ("app.kubernetes.io/name".to_owned(), app_name.to_owned()),
        ("app.kubernetes.io/part-of".to_owned(), "suyori".to_owned()),
    ])
}

fn build_object_meta(
    name: String,
    namespace: Option<&str>,
    labels: BTreeMap<String, String>,
    annotations: Option<BTreeMap<String, String>>,
    owner_refs: &[OwnerReference],
) -> ObjectMeta {
    ObjectMeta {
        name: Some(name),
        namespace: namespace.map(str::to_owned),
        labels: Some(labels),
        annotations,
        owner_references: if owner_refs.is_empty() {
            None
        } else {
            Some(owner_refs.to_vec())
        },
        ..ObjectMeta::default()
    }
}

fn build_config_map(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    data: BTreeMap<String, String>,
    config_sha256: &str,
) -> ConfigMap {
    let annotations = BTreeMap::from([(
        CONFIG_SHA256_ANNOTATION.to_owned(),
        config_sha256.to_owned(),
    )]);

    ConfigMap {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-config"),
            namespace,
            common_labels(instance_name, "core"),
            Some(annotations),
            owner_refs,
        ),
        data: Some(data),
        ..ConfigMap::default()
    }
}
