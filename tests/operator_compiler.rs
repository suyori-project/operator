//! Tests for Suyori CRD generation, Draft 2020-12 schema validation,
//! HA fail-fast invariants, hardened Kubernetes manifests, and CLI CRD export.

use std::collections::BTreeMap;
use std::process::Command;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use serde_json::{Value, json};
use suyori_operator::compiler::{
    CONFIG_MOUNT_PATH, CONFIG_SHA256_ANNOTATION, DISTROLESS_NONROOT_UID,
    POSTGRES_SECRET_MOUNT_PATH, SECURITY_SECRET_MOUNT_PATH,
};
use suyori_operator::crds::{
    AllowedProtocol, CatalogDefinitionSpec, CatalogSeedStatus, CatalogSourceSpec,
    CircuitBreakerSpec, ClientTransportBackend, ClientTransportSpec, ClientVariantMatchSpec,
    ClientVariantSpec, DeduplicateBy, DegradedBehavior, DeliveryPolicySpec, DomainPrecedenceSpec,
    EmptyBehavior, HwAccelKind, IdentitySpec, InfraBackendKind, InfraBackendSpec,
    InfrastructureSpec, LibraryStatus, LibrarySyncSpec, MediaDomain, MediaRelayAutoscalingSpec,
    MediaRelayRevocationSpec, MediaRelaySecretRef, MediaRelaySpec, MetadataPrecedenceSpec,
    MetadataSpec, OutboxQueueBackend, OutboxQueueSpec, PluginCategory, PluginOpaqueConfig,
    PolicyBindingSpec, PostgresSecretRef, PostgresTlsMode, Predicate, PredicateField, PredicateOp,
    ProvisioningMode, RankingProfileSpec, RbacRoleSpec, RbacSpec, RelationExistsPredicate,
    RelationType, SecuritySecretRef, ShelfDefinitionSpec, ShelfPlacement, ShelfPlacementLayoutSpec,
    ShelfPolicySpec, ShelfSourceSpec, SmartViewBuiltin, SmartViewDefinition, SmartViewDomain,
    SmartViewScoringRule, SmartViewSortField, SmartViewSortRule, SmartViewUse, SortDirection,
    SuyoriCatalog, SuyoriCatalogSpec, SuyoriInstance, SuyoriInstanceSpec, SuyoriPlugin,
    SuyoriPluginSpec, SuyoriShelfLayout, SuyoriShelfLayoutSpec, SuyoriSmartView,
    SuyoriSmartViewSpec, TrackerConflictPolicy, TrackerSyncRole, TrackerSyncSpec,
    UnsupportedStatusStrategy, all_crds, render_crds_yaml,
};
use suyori_operator::{OperatorError, SchemaKind, compile_instance, validate_yaml_document};

#[path = "support/controller.rs"]
mod controller;
#[path = "support/instance.rs"]
mod instance;
#[path = "support/media_relay.rs"]
mod media_relay;
#[path = "support/mounts.rs"]
mod mounts;
#[path = "support/policy_refs.rs"]
mod policy_refs;
#[path = "support/presentation.rs"]
mod presentation;
#[path = "support/v1_contract.rs"]
mod v1_contract;
#[path = "support/validation.rs"]
mod validation;

use instance::*;
use presentation::*;

#[path = "support/definitions.rs"]
mod definitions;

#[test]
fn compiles_full_ha_instance_and_verifies_security_and_isolation() {
    let instance = sample_ha_instance();
    let plugins = sample_plugins();
    let catalogs = sample_catalogs();
    let smart_views = sample_smart_views();
    let shelf_layouts = sample_shelf_layouts();

    let compiled = compile_instance(&instance, &plugins, &catalogs, &smart_views, &shelf_layouts)
        .expect("HA SuyoriInstance compilation should succeed");

    // 1. Every compiled YAML passes canonical Draft 2020-12 JSON Schema validation.
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("config.yaml must pass config.schema.json");
    let catalogs_yaml = compiled
        .catalogs_yaml
        .as_deref()
        .expect("catalogs.yaml should be generated");
    validate_yaml_document(SchemaKind::CatalogBundle, catalogs_yaml)
        .expect("catalogs.yaml must pass catalog-bundle.schema.json");
    let sv_yaml = compiled
        .smart_views_yaml
        .as_deref()
        .expect("smart-views.yaml should be generated");
    validate_yaml_document(SchemaKind::SmartViewBundle, sv_yaml)
        .expect("smart-views.yaml must pass smart-view-bundle.schema.json");
    let shelves_yaml = compiled
        .shelves_yaml
        .as_deref()
        .expect("shelves.yaml should be generated");
    validate_yaml_document(SchemaKind::ShelfBundle, shelves_yaml)
        .expect("shelves.yaml must pass shelf-bundle.schema.json");

    // Verify plugin and catalog filtering excluded unrelated instance resources.
    let cfg_doc: Value = serde_norway::from_str(&compiled.config_yaml).expect("valid YAML");
    assert_eq!(
        cfg_doc.pointer("/presentation/catalog_files"),
        Some(&json!(["./catalogs.yaml"]))
    );
    let catalog_doc: Value = serde_norway::from_str(catalogs_yaml).expect("valid catalogs YAML");
    let catalog_ids: Vec<&str> = catalog_doc
        .pointer("/catalogs")
        .and_then(Value::as_array)
        .expect("catalogs array")
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(
        catalog_ids,
        vec![
            "anime_trending",
            "anime_because_you_watched",
            "local_anime_canonical"
        ]
    );
    let plugin_ids: Vec<&str> = cfg_doc
        .pointer("/plugins")
        .and_then(Value::as_array)
        .expect("plugins array")
        .iter()
        .filter_map(|p| p.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(
        plugin_ids,
        vec!["identity_oidc", "library_anilist", "metadata_anilist"]
    );

    // 2. Verify ConfigMap contents, SHA-256 hash annotation, and ownerReference.
    assert_eq!(
        compiled.config_map.metadata.name.as_deref(),
        Some("suyori-prod-config")
    );
    assert_eq!(compiled.config_sha256.len(), 64);
    assert!(
        compiled
            .config_sha256
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let cm_annotations = compiled
        .config_map
        .metadata
        .annotations
        .as_ref()
        .expect("ConfigMap annotations");
    assert_eq!(
        cm_annotations.get(CONFIG_SHA256_ANNOTATION),
        Some(&compiled.config_sha256)
    );
    let cm_data = compiled.config_map.data.as_ref().expect("ConfigMap data");
    assert!(cm_data.contains_key("config.yaml"));
    assert!(cm_data.contains_key("catalogs.yaml"));
    assert!(cm_data.contains_key("smart-views.yaml"));
    assert!(cm_data.contains_key("shelves.yaml"));
    assert_eq!(
        compiled
            .config_map
            .metadata
            .owner_references
            .as_ref()
            .map(Vec::len),
        Some(1)
    );

    // 3. Verify hardened nonroot distroless Deployment.
    assert_eq!(
        compiled.deployment.metadata.name.as_deref(),
        Some("suyori-prod-core")
    );
    let deploy_spec = &compiled.deployment.spec;
    assert_eq!(deploy_spec.replicas, Some(3));
    let pod_annotations = deploy_spec
        .template
        .metadata
        .as_ref()
        .and_then(|m| m.annotations.as_ref())
        .expect("Pod template annotations");
    assert_eq!(
        pod_annotations.get(CONFIG_SHA256_ANNOTATION),
        Some(&compiled.config_sha256),
        "Deployment pod template must carry config SHA-256 annotation for rolling restarts"
    );

    let pod_spec = deploy_spec.template.spec.as_ref().expect("PodSpec");
    assert_eq!(pod_spec.automount_service_account_token, Some(false));
    let pod_sec = pod_spec
        .security_context
        .as_ref()
        .expect("PodSecurityContext");
    assert_eq!(pod_sec.run_as_non_root, Some(true));
    assert_eq!(pod_sec.run_as_user, Some(DISTROLESS_NONROOT_UID));
    assert_eq!(pod_sec.run_as_group, Some(DISTROLESS_NONROOT_UID));
    assert_eq!(pod_sec.fs_group, Some(DISTROLESS_NONROOT_UID));
    assert_eq!(
        pod_sec.seccomp_profile.as_ref().map(|p| p.type_.as_str()),
        Some("RuntimeDefault")
    );

    let core_container = pod_spec.containers.first().expect("core container");
    assert_eq!(core_container.name, "core");
    assert_eq!(
        core_container.args.as_deref(),
        Some(
            &[
                "--config".to_owned(),
                format!("{CONFIG_MOUNT_PATH}/config.yaml")
            ][..]
        )
    );
    let container_sec = core_container
        .security_context
        .as_ref()
        .expect("Container SecurityContext");
    assert_eq!(container_sec.run_as_non_root, Some(true));
    assert_eq!(container_sec.read_only_root_filesystem, Some(true));
    assert_eq!(container_sec.allow_privilege_escalation, Some(false));
    assert_eq!(
        container_sec
            .capabilities
            .as_ref()
            .and_then(|c| c.drop.as_deref()),
        Some(&["ALL".to_owned()][..])
    );

    let mounts = core_container.volume_mounts.as_ref().expect("volumeMounts");
    assert!(
        mounts
            .iter()
            .any(|m| { m.mount_path == CONFIG_MOUNT_PATH && m.read_only == Some(true) })
    );
    assert!(
        mounts
            .iter()
            .any(|m| { m.mount_path == POSTGRES_SECRET_MOUNT_PATH && m.read_only == Some(true) })
    );
    assert!(
        mounts
            .iter()
            .any(|m| { m.mount_path == SECURITY_SECRET_MOUNT_PATH && m.read_only == Some(true) })
    );
    assert!(
        mounts
            .iter()
            .filter(|m| m.name.contains("secret"))
            .all(|m| m.mount_path.starts_with("/run/secrets/"))
    );

    let container_ports: Vec<(&str, i32)> = core_container
        .ports
        .as_ref()
        .expect("container ports")
        .iter()
        .map(|p| (p.name.as_deref().unwrap_or(""), p.container_port))
        .collect();
    assert_eq!(container_ports, vec![("public", 8080), ("ops", 9090)]);

    // 4. Verify isolated Services (public exposes ONLY 8080, ops exposes ONLY 9090).
    assert_eq!(
        compiled.public_service.metadata.name.as_deref(),
        Some("suyori-prod-public")
    );
    let pub_ports = compiled
        .public_service
        .spec
        .as_ref()
        .and_then(|s| s.ports.as_ref())
        .expect("public service ports");
    assert_eq!(pub_ports.len(), 1);
    assert_eq!(pub_ports[0].port, 8080);

    assert_eq!(
        compiled.ops_service.metadata.name.as_deref(),
        Some("suyori-prod-ops")
    );
    let ops_ports = compiled
        .ops_service
        .spec
        .as_ref()
        .and_then(|s| s.ports.as_ref())
        .expect("ops service ports");
    assert_eq!(ops_ports.len(), 1);
    assert_eq!(ops_ports[0].port, 9090);

    // 5. Verify NetworkPolicy strictly isolates port 9090 to ops-ui or monitoring pods.
    assert_eq!(
        compiled.network_policy.metadata.name.as_deref(),
        Some("suyori-prod-ops-isolation")
    );
    let np_spec = compiled
        .network_policy
        .spec
        .as_ref()
        .expect("NetworkPolicy spec");
    assert_eq!(
        np_spec.policy_types.as_deref(),
        Some(&["Ingress".to_owned()][..])
    );
    let ingress_rules = np_spec.ingress.as_ref().expect("ingress rules");
    assert_eq!(ingress_rules.len(), 2);

    let unrestricted = ingress_rules.iter().find(|r| r.from.is_none()).unwrap();
    let ports = unrestricted.ports.as_ref().unwrap();
    assert_eq!(ports.len(), 1);
    assert_eq!(ports[0].port, Some(IntOrString::String("public".into())));
    let ops_rule = ingress_rules
        .iter()
        .find(|rule| {
            rule.ports.as_ref().is_some_and(|ports| {
                ports
                    .iter()
                    .any(|p| p.port == Some(IntOrString::String("ops".into())))
            })
        })
        .expect("port 9090 ingress rule must exist");

    let ops_peers = ops_rule
        .from
        .as_ref()
        .expect("port 9090 rule must explicitly restrict peer sources");
    assert_eq!(ops_peers.len(), 2);
    let allowed_components: Vec<&str> = ops_peers
        .iter()
        .filter_map(|peer| {
            peer.pod_selector
                .as_ref()?
                .match_labels
                .as_ref()?
                .get("app.kubernetes.io/component")
                .map(String::as_str)
        })
        .collect();
    assert_eq!(allowed_components, vec!["ops-ui", "monitoring"]);
}

#[test]
fn config_hash_is_deterministic_and_sensitive_to_changes() {
    let instance = sample_ha_instance();
    let plugins = sample_plugins();
    let mut reversed_plugins = plugins.clone();
    reversed_plugins.reverse();

    let catalogs = sample_catalogs();
    let mut reversed_catalogs = catalogs.clone();
    reversed_catalogs.reverse();
    let smart_views = sample_smart_views();
    let shelf_layouts = sample_shelf_layouts();

    let first = compile_instance(&instance, &plugins, &catalogs, &smart_views, &shelf_layouts)
        .expect("first compile succeeds");
    let second = compile_instance(
        &instance,
        &reversed_plugins,
        &reversed_catalogs,
        &smart_views,
        &shelf_layouts,
    )
    .expect("second compile succeeds");

    assert_eq!(first.config_sha256, second.config_sha256);
    assert_eq!(first.config_yaml, second.config_yaml);
    assert_eq!(first.catalogs_yaml, second.catalogs_yaml);

    let mut modified_plugins = plugins;
    modified_plugins[0].spec.timeout_ms = Some(15_000);
    let third = compile_instance(
        &instance,
        &modified_plugins,
        &catalogs,
        &smart_views,
        &shelf_layouts,
    )
    .expect("modified compile succeeds");
    assert_ne!(first.config_sha256, third.config_sha256);
}
