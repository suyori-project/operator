//! Pure declarative compiler translating Suyori CRDs into validated YAML configurations
//! and hardened Kubernetes manifests.

use std::collections::{BTreeMap, BTreeSet};

use k8s_openapi::api::apps::v1::{Deployment, DeploymentSpec};
use k8s_openapi::api::core::v1::{
    Capabilities, ConfigMap, ConfigMapVolumeSource, Container, ContainerPort, PodSecurityContext,
    PodSpec, PodTemplateSpec, SeccompProfile, SecretVolumeSource, SecurityContext, Service,
    ServicePort, ServiceSpec, Volume, VolumeMount,
};
use k8s_openapi::api::networking::v1::{
    NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicyPeer, NetworkPolicyPort,
    NetworkPolicySpec,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use kube::Resource;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::OperatorError;
use crate::crds::{
    CircuitBreakerSpec, DeliveryPolicySpec, IdentitySpec, InfraBackendKind, InfrastructureSpec,
    LibrarySyncSpec, MetadataSpec, OutboxQueueBackend, PluginCategory, PluginOpaqueConfig,
    PostgresTlsMode, RankingProfileSpec, ShelfPlacementLayoutSpec, ShelfPolicySpec,
    SmartViewDefinition, SuyoriInstance, SuyoriPlugin, SuyoriShelfLayout, SuyoriSmartView,
};
use crate::schema::{SchemaKind, validate_json_value, validate_yaml_document};

/// Annotation key storing the deterministic SHA-256 digest of compiled ConfigMap data.
pub const CONFIG_SHA256_ANNOTATION: &str = "suyori.io/config-sha256";
/// Nonroot distroless UID/GID used for `suyori-core` containers.
pub const DISTROLESS_NONROOT_UID: i64 = 65532;
/// Standard ConfigMap mount path inside `suyori-core` containers.
pub const CONFIG_MOUNT_PATH: &str = "/etc/suyori";
/// Standard PostgreSQL secret mount path inside `suyori-core` containers.
pub const POSTGRES_SECRET_MOUNT_PATH: &str = "/run/secrets/postgres";
/// Standard security secret mount path inside `suyori-core` containers.
pub const SECURITY_SECRET_MOUNT_PATH: &str = "/run/secrets/security";

/// Output of the pure declarative compiler for a single [`SuyoriInstance`].
#[derive(Debug, Clone)]
pub struct CompiledResources {
    /// Compiled and schema-validated `ServerConfig` YAML (`config.yaml`).
    pub config_yaml: String,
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
}

#[derive(Debug, Serialize)]
struct CompiledServerConfig<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    server: CompiledServerSection<'a>,
    database: CompiledDatabaseSection,
    security: CompiledSecuritySection,
    infrastructure: &'a InfrastructureSpec,
    plugins: Vec<CompiledPluginEntry<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<&'a IdentitySpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<&'a MetadataSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_sync: Option<&'a LibrarySyncSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    ranking_profiles: &'a BTreeMap<String, RankingProfileSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    delivery_policies: &'a BTreeMap<String, DeliveryPolicySpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presentation: Option<CompiledPresentationSection>,
}

#[derive(Debug, Serialize)]
struct CompiledServerSection<'a> {
    public_listen: String,
    ops_listen: String,
    ha_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    hot_reload: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    otel_endpoint: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct CompiledDatabaseSection {
    postgres: CompiledPostgresSection,
}

#[derive(Debug, Serialize)]
struct CompiledPostgresSection {
    dsn_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_connections: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tls_mode: Option<PostgresTlsMode>,
}

#[derive(Debug, Serialize)]
struct CompiledSecuritySection {
    token_encryption_key_file: String,
    session_signing_key_file: String,
}

#[derive(Debug, Serialize)]
struct CompiledPluginEntry<'a> {
    id: &'a str,
    endpoint: &'a str,
    categories: &'a [PluginCategory],
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_concurrency: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    circuit_breaker: Option<&'a CircuitBreakerSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    secret_files: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<&'a PluginOpaqueConfig>,
}

#[derive(Debug, Serialize)]
struct CompiledPresentationSection {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    smart_view_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shelf_files: Vec<String>,
}

#[derive(Debug, Serialize)]
struct CompiledSmartViewBundle<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    views: Vec<&'a SmartViewDefinition>,
}

#[derive(Debug, Serialize)]
struct CompiledShelfBundle<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    policy: ShelfPolicySpec,
    layouts: Vec<&'a ShelfPlacementLayoutSpec>,
}

/// Compile a [`SuyoriInstance`] and its dependent CRDs into schema-validated YAML configs
/// and hardened Kubernetes manifests.
pub fn compile_instance(
    instance: &SuyoriInstance,
    plugins: &[SuyoriPlugin],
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
        .filter(|plugin| plugin.spec.instance_ref == instance_name)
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

    let mut matched_smart_views: Vec<&SuyoriSmartView> = smart_views
        .iter()
        .filter(|sv| sv.spec.instance_ref == instance_name)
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
        .filter(|sl| sl.spec.instance_ref == instance_name)
        .collect();
    matched_shelf_layouts.sort_by(|a, b| {
        a.metadata
            .name
            .as_deref()
            .unwrap_or("")
            .cmp(b.metadata.name.as_deref().unwrap_or(""))
    });

    let smart_views_yaml = compile_smart_views(&matched_smart_views)?;
    let shelves_yaml = compile_shelf_layouts(&matched_shelf_layouts)?;

    let config_yaml = compile_server_config(
        instance,
        &matched_plugins,
        smart_views_yaml.is_some(),
        shelves_yaml.is_some(),
    )?;

    let mut cm_data = BTreeMap::new();
    cm_data.insert("config.yaml".to_owned(), config_yaml.clone());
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
    );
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
        instance.spec.public_port,
        instance.spec.ops_port,
    );

    Ok(CompiledResources {
        config_yaml,
        smart_views_yaml,
        shelves_yaml,
        config_sha256,
        config_map,
        deployment,
        public_service,
        ops_service,
        network_policy,
    })
}

fn validate_instance_basics(instance: &SuyoriInstance) -> Result<&str, OperatorError> {
    let name = instance
        .metadata
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| {
            OperatorError::InvalidInstance("metadata.name must be non-empty".to_owned())
        })?;

    if instance.spec.replicas < 0 {
        return Err(OperatorError::InvalidReplicas(instance.spec.replicas));
    }

    if instance.spec.public_port == 0
        || instance.spec.ops_port == 0
        || instance.spec.public_port == instance.spec.ops_port
    {
        return Err(OperatorError::InvalidPorts {
            public_port: instance.spec.public_port,
            ops_port: instance.spec.ops_port,
        });
    }

    if instance.spec.image.trim().is_empty() {
        return Err(OperatorError::InvalidInstance(
            "spec.image must be non-empty".to_owned(),
        ));
    }

    validate_secret_name(
        &instance.spec.postgres_secret_ref.name,
        "spec.postgres_secret_ref.name",
    )?;
    validate_secret_key(
        &instance.spec.postgres_secret_ref.dsn_key,
        "spec.postgres_secret_ref.dsn_key",
    )?;
    validate_secret_name(
        &instance.spec.security_secret_ref.name,
        "spec.security_secret_ref.name",
    )?;
    validate_secret_key(
        &instance.spec.security_secret_ref.token_encryption_key,
        "spec.security_secret_ref.token_encryption_key",
    )?;
    validate_secret_key(
        &instance.spec.security_secret_ref.session_signing_key,
        "spec.security_secret_ref.session_signing_key",
    )?;

    Ok(name)
}

fn validate_secret_name(name: &str, field: &str) -> Result<(), OperatorError> {
    if name.trim().is_empty() {
        return Err(OperatorError::InvalidInstance(format!(
            "{field} must be non-empty"
        )));
    }
    Ok(())
}

fn validate_secret_key(key: &str, field: &str) -> Result<(), OperatorError> {
    if key.trim().is_empty() || key.contains('/') || key.contains('\\') || key.contains("..") {
        return Err(OperatorError::InvalidInstance(format!(
            "{field} must be a single non-empty filename without path separators"
        )));
    }
    Ok(())
}

fn compile_server_config(
    instance: &SuyoriInstance,
    plugins: &[&SuyoriPlugin],
    has_smart_views: bool,
    has_shelves: bool,
) -> Result<String, OperatorError> {
    let mut violations = Vec::new();
    check_ha_and_topology(instance, &mut violations);
    check_unique_plugin_ids(plugins, &mut violations);
    if !violations.is_empty() {
        violations.sort();
        return Err(OperatorError::HaTopologyViolation { violations });
    }

    let presentation = if has_smart_views || has_shelves {
        Some(CompiledPresentationSection {
            smart_view_files: if has_smart_views {
                vec!["./smart-views.yaml".to_owned()]
            } else {
                Vec::new()
            },
            shelf_files: if has_shelves {
                vec!["./shelves.yaml".to_owned()]
            } else {
                Vec::new()
            },
        })
    } else {
        None
    };

    let compiled_plugins = plugins
        .iter()
        .map(|plugin| CompiledPluginEntry {
            id: &plugin.spec.plugin_id,
            endpoint: &plugin.spec.endpoint,
            categories: &plugin.spec.categories,
            enabled: plugin.spec.enabled,
            timeout_ms: plugin.spec.timeout_ms,
            max_concurrency: plugin.spec.max_concurrency,
            circuit_breaker: plugin.spec.circuit_breaker.as_ref(),
            secret_files: &plugin.spec.secret_files,
            config: plugin.spec.config.as_ref(),
        })
        .collect();

    let server_cfg = CompiledServerConfig {
        api_version: "suyori.io/v1",
        kind: "ServerConfig",
        server: CompiledServerSection {
            public_listen: format!("0.0.0.0:{}", instance.spec.public_port),
            ops_listen: format!("0.0.0.0:{}", instance.spec.ops_port),
            ha_mode: instance.spec.ha_mode,
            hot_reload: instance.spec.hot_reload,
            otel_endpoint: instance.spec.otel_endpoint.as_deref(),
        },
        database: CompiledDatabaseSection {
            postgres: CompiledPostgresSection {
                dsn_file: format!(
                    "file://{POSTGRES_SECRET_MOUNT_PATH}/{}",
                    instance.spec.postgres_secret_ref.dsn_key
                ),
                max_connections: instance.spec.postgres_secret_ref.max_connections,
                tls_mode: instance.spec.postgres_secret_ref.tls_mode,
            },
        },
        security: CompiledSecuritySection {
            token_encryption_key_file: format!(
                "file://{SECURITY_SECRET_MOUNT_PATH}/{}",
                instance.spec.security_secret_ref.token_encryption_key
            ),
            session_signing_key_file: format!(
                "file://{SECURITY_SECRET_MOUNT_PATH}/{}",
                instance.spec.security_secret_ref.session_signing_key
            ),
        },
        infrastructure: &instance.spec.infrastructure,
        plugins: compiled_plugins,
        identity: instance.spec.identity.as_ref(),
        metadata: instance.spec.metadata.as_ref(),
        library_sync: instance.spec.library_sync.as_ref(),
        ranking_profiles: &instance.spec.ranking_profiles,
        delivery_policies: &instance.spec.delivery_policies,
        presentation,
    };

    let json_value = serde_json::to_value(&server_cfg)?;
    validate_json_value(SchemaKind::ServerConfig, &json_value)?;

    let yaml = serde_norway::to_string(&server_cfg)?;
    validate_yaml_document(SchemaKind::ServerConfig, &yaml)?;
    Ok(yaml)
}

fn check_ha_and_topology(instance: &SuyoriInstance, violations: &mut Vec<String>) {
    let infra = &instance.spec.infrastructure;
    let backends = [
        ("event_bus", &infra.event_bus),
        ("distributed_cache", &infra.distributed_cache),
        ("presence_store", &infra.presence_store),
        ("lease_coordinator", &infra.lease_coordinator),
    ];

    if instance.spec.ha_mode {
        for (subsystem, spec) in backends {
            if spec.backend == InfraBackendKind::InMemory {
                violations.push(format!(
                    "ha-topology: ha_mode=true rejects 'in_memory' backend for infrastructure.{subsystem}"
                ));
            }
        }
    }

    for (subsystem, spec) in backends {
        if spec.backend.requires_endpoint()
            && spec
                .endpoint
                .as_deref()
                .is_none_or(|ep| ep.trim().is_empty())
        {
            violations.push(format!(
                "ha-topology: infrastructure.{subsystem} backend '{}' requires a non-empty 'endpoint'",
                spec.backend.as_str()
            ));
        }
    }

    if infra.outbox_queue.backend == OutboxQueueBackend::Nats
        && infra
            .outbox_queue
            .endpoint
            .as_deref()
            .is_none_or(|ep| ep.trim().is_empty())
    {
        violations.push(
            "ha-topology: infrastructure.outbox_queue backend 'nats' requires a non-empty 'endpoint'"
                .to_owned(),
        );
    }
}

fn check_unique_plugin_ids(plugins: &[&SuyoriPlugin], violations: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for plugin in plugins {
        if !seen.insert(plugin.spec.plugin_id.as_str()) {
            violations.push(format!(
                "semantic: duplicate plugin_id '{}'",
                plugin.spec.plugin_id
            ));
        }
    }
}

fn compile_smart_views(smart_views: &[&SuyoriSmartView]) -> Result<Option<String>, OperatorError> {
    if smart_views.is_empty() {
        return Ok(None);
    }

    let mut views = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut duplicates = Vec::new();

    for sv in smart_views {
        for view in &sv.spec.views {
            if !seen_ids.insert(view.id.as_str()) {
                duplicates.push(format!("semantic: duplicate smart view id '{}'", view.id));
            }
            views.push(view);
        }
    }

    if !duplicates.is_empty() {
        duplicates.sort();
        return Err(OperatorError::HaTopologyViolation {
            violations: duplicates,
        });
    }

    let bundle = CompiledSmartViewBundle {
        api_version: "suyori.io/v1",
        kind: "SmartViewBundle",
        views,
    };

    let json_value = serde_json::to_value(&bundle)?;
    validate_json_value(SchemaKind::SmartViewBundle, &json_value)?;

    let yaml = serde_norway::to_string(&bundle)?;
    validate_yaml_document(SchemaKind::SmartViewBundle, &yaml)?;
    Ok(Some(yaml))
}

fn compile_shelf_layouts(
    shelf_layouts: &[&SuyoriShelfLayout],
) -> Result<Option<String>, OperatorError> {
    if shelf_layouts.is_empty() {
        return Ok(None);
    }

    let allow_profile_overrides = shelf_layouts
        .iter()
        .all(|sl| sl.spec.policy.allow_profile_overrides);
    let mut locked_ids = BTreeSet::new();
    let mut layouts = Vec::new();
    let mut seen_placements = BTreeSet::new();
    let mut violations = Vec::new();

    for sl in shelf_layouts {
        for locked in &sl.spec.policy.locked_shelf_ids {
            locked_ids.insert(locked.clone());
        }
        for layout in &sl.spec.layouts {
            if !seen_placements.insert(layout.placement) {
                violations.push(format!(
                    "semantic: duplicate shelf layout placement '{}'",
                    layout.placement.as_str()
                ));
            }
            let mut seen_shelves = BTreeSet::new();
            for shelf in &layout.shelves {
                if !seen_shelves.insert(shelf.id.as_str()) {
                    violations.push(format!(
                        "semantic: duplicate shelf id '{}' in placement '{}'",
                        shelf.id,
                        layout.placement.as_str()
                    ));
                }
            }
            layouts.push(layout);
        }
    }

    if !violations.is_empty() {
        violations.sort();
        return Err(OperatorError::HaTopologyViolation { violations });
    }

    let bundle = CompiledShelfBundle {
        api_version: "suyori.io/v1",
        kind: "ShelfBundle",
        policy: ShelfPolicySpec {
            allow_profile_overrides,
            locked_shelf_ids: locked_ids.into_iter().collect(),
        },
        layouts,
    };

    let json_value = serde_json::to_value(&bundle)?;
    validate_json_value(SchemaKind::ShelfBundle, &json_value)?;

    let yaml = serde_norway::to_string(&bundle)?;
    validate_yaml_document(SchemaKind::ShelfBundle, &yaml)?;
    Ok(Some(yaml))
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

fn common_labels(instance_name: &str, component: &str) -> BTreeMap<String, String> {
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
        (
            "app.kubernetes.io/name".to_owned(),
            "suyori-core".to_owned(),
        ),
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

fn build_deployment(
    instance: &SuyoriInstance,
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    config_sha256: &str,
) -> Deployment {
    let pod_labels = common_labels(instance_name, "core");
    let selector_labels = core_selector_labels(instance_name);
    let pod_annotations = BTreeMap::from([(
        CONFIG_SHA256_ANNOTATION.to_owned(),
        config_sha256.to_owned(),
    )]);

    let container = Container {
        name: "core".to_owned(),
        image: Some(instance.spec.image.clone()),
        args: Some(vec![
            "--config".to_owned(),
            format!("{CONFIG_MOUNT_PATH}/config.yaml"),
        ]),
        ports: Some(vec![
            ContainerPort {
                name: Some("public".to_owned()),
                container_port: i32::from(instance.spec.public_port),
                protocol: Some("TCP".to_owned()),
                ..ContainerPort::default()
            },
            ContainerPort {
                name: Some("ops".to_owned()),
                container_port: i32::from(instance.spec.ops_port),
                protocol: Some("TCP".to_owned()),
                ..ContainerPort::default()
            },
        ]),
        security_context: Some(SecurityContext {
            allow_privilege_escalation: Some(false),
            capabilities: Some(Capabilities {
                drop: Some(vec!["ALL".to_owned()]),
                ..Capabilities::default()
            }),
            read_only_root_filesystem: Some(true),
            run_as_group: Some(DISTROLESS_NONROOT_UID),
            run_as_non_root: Some(true),
            run_as_user: Some(DISTROLESS_NONROOT_UID),
            ..SecurityContext::default()
        }),
        volume_mounts: Some(vec![
            VolumeMount {
                name: "config".to_owned(),
                mount_path: CONFIG_MOUNT_PATH.to_owned(),
                read_only: Some(true),
                ..VolumeMount::default()
            },
            VolumeMount {
                name: "postgres-secret".to_owned(),
                mount_path: POSTGRES_SECRET_MOUNT_PATH.to_owned(),
                read_only: Some(true),
                ..VolumeMount::default()
            },
            VolumeMount {
                name: "security-secret".to_owned(),
                mount_path: SECURITY_SECRET_MOUNT_PATH.to_owned(),
                read_only: Some(true),
                ..VolumeMount::default()
            },
        ]),
        ..Container::default()
    };

    let volumes = vec![
        Volume {
            name: "config".to_owned(),
            config_map: Some(ConfigMapVolumeSource {
                name: format!("suyori-{instance_name}-config"),
                ..ConfigMapVolumeSource::default()
            }),
            ..Volume::default()
        },
        Volume {
            name: "postgres-secret".to_owned(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(instance.spec.postgres_secret_ref.name.clone()),
                default_mode: Some(0o400),
                ..SecretVolumeSource::default()
            }),
            ..Volume::default()
        },
        Volume {
            name: "security-secret".to_owned(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(instance.spec.security_secret_ref.name.clone()),
                default_mode: Some(0o400),
                ..SecretVolumeSource::default()
            }),
            ..Volume::default()
        },
    ];

    Deployment {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-core"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: DeploymentSpec {
            replicas: Some(instance.spec.replicas),
            selector: LabelSelector {
                match_labels: Some(selector_labels),
                ..LabelSelector::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(pod_labels),
                    annotations: Some(pod_annotations),
                    ..ObjectMeta::default()
                }),
                spec: Some(PodSpec {
                    automount_service_account_token: Some(false),
                    security_context: Some(PodSecurityContext {
                        fs_group: Some(DISTROLESS_NONROOT_UID),
                        run_as_group: Some(DISTROLESS_NONROOT_UID),
                        run_as_non_root: Some(true),
                        run_as_user: Some(DISTROLESS_NONROOT_UID),
                        seccomp_profile: Some(SeccompProfile {
                            type_: "RuntimeDefault".to_owned(),
                            ..SeccompProfile::default()
                        }),
                        ..PodSecurityContext::default()
                    }),
                    containers: vec![container],
                    volumes: Some(volumes),
                    ..PodSpec::default()
                }),
            },
            ..DeploymentSpec::default()
        },
        ..Deployment::default()
    }
}

fn build_public_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    public_port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-public"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(core_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("public".to_owned()),
                port: i32::from(public_port),
                target_port: Some(IntOrString::String("public".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

fn build_ops_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    ops_port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-ops"),
            namespace,
            common_labels(instance_name, "core-ops"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(core_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("ops".to_owned()),
                port: i32::from(ops_port),
                target_port: Some(IntOrString::String("ops".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

fn build_network_policy(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    public_port: u16,
    ops_port: u16,
) -> NetworkPolicy {
    let ops_ui_peer = NetworkPolicyPeer {
        pod_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "app.kubernetes.io/component".to_owned(),
                "ops-ui".to_owned(),
            )])),
            ..LabelSelector::default()
        }),
        ..NetworkPolicyPeer::default()
    };

    let monitoring_peer = NetworkPolicyPeer {
        pod_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "app.kubernetes.io/component".to_owned(),
                "monitoring".to_owned(),
            )])),
            ..LabelSelector::default()
        }),
        ..NetworkPolicyPeer::default()
    };

    NetworkPolicy {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-ops-isolation"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: Some(NetworkPolicySpec {
            pod_selector: Some(LabelSelector {
                match_labels: Some(core_selector_labels(instance_name)),
                ..LabelSelector::default()
            }),
            policy_types: Some(vec!["Ingress".to_owned()]),
            ingress: Some(vec![
                NetworkPolicyIngressRule {
                    ports: Some(vec![NetworkPolicyPort {
                        protocol: Some("TCP".to_owned()),
                        port: Some(IntOrString::Int(i32::from(public_port))),
                        ..NetworkPolicyPort::default()
                    }]),
                    from: None,
                },
                NetworkPolicyIngressRule {
                    ports: Some(vec![NetworkPolicyPort {
                        protocol: Some("TCP".to_owned()),
                        port: Some(IntOrString::Int(i32::from(ops_port))),
                        ..NetworkPolicyPort::default()
                    }]),
                    from: Some(vec![ops_ui_peer, monitoring_peer]),
                },
            ]),
            ..NetworkPolicySpec::default()
        }),
    }
}
