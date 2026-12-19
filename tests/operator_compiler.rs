//! Exhaustive tests for Suyori CRD generation, Draft 2020-12 schema validation,
//! HA fail-fast invariants, hardened Kubernetes manifests, and CLI CRD export.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex};

use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use serde_json::{Value, json};
use suyori_operator::compiler::{
    CONFIG_MOUNT_PATH, CONFIG_SHA256_ANNOTATION, DISTROLESS_NONROOT_UID,
    POSTGRES_SECRET_MOUNT_PATH, SECURITY_SECRET_MOUNT_PATH,
};
use suyori_operator::crds::{
    AllowedProtocol, CircuitBreakerSpec, ClientTransportBackend, ClientTransportSpec,
    DeduplicateBy, DegradedBehavior, DeliveryPolicySpec, DomainPrecedenceSpec, EmptyBehavior,
    HwAccelKind, IdentitySpec, InfraBackendKind, InfraBackendSpec, InfrastructureSpec,
    LibrarySyncSpec, MediaDomain, MetadataPrecedenceSpec, MetadataSpec, OutboxQueueBackend,
    OutboxQueueSpec, PluginCategory, PluginOpaqueConfig, PostgresSecretRef, PostgresTlsMode,
    Predicate, PredicateField, PredicateOp, RankingProfileSpec, RbacRoleSpec, RbacSpec,
    RelationExistsPredicate, RelationType, SecuritySecretRef, ShelfDefinitionSpec, ShelfPlacement,
    ShelfPlacementLayoutSpec, ShelfPolicySpec, ShelfSourceSpec, SmartViewBuiltin,
    SmartViewDefinition, SmartViewDomain, SmartViewScoringRule, SmartViewSortField,
    SmartViewSortRule, SmartViewUse, SortDirection, SuyoriInstance, SuyoriInstanceSpec,
    SuyoriPlugin, SuyoriPluginSpec, SuyoriShelfLayout, SuyoriShelfLayoutSpec, SuyoriSmartView,
    SuyoriSmartViewSpec, TrackerConflictPolicy, TrackerSyncRole, TrackerSyncSpec,
    UnsupportedStatusStrategy, all_crds, render_crds_yaml,
};
use suyori_operator::reconciler::{FIELD_MANAGER, ReconcileContext, reconcile};
use suyori_operator::{OperatorError, SchemaKind, compile_instance, validate_yaml_document};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn ha_infrastructure() -> InfrastructureSpec {
    InfrastructureSpec {
        event_bus: InfraBackendSpec {
            backend: InfraBackendKind::Postgres,
            endpoint: None,
            auth_file: None,
        },
        client_transport: ClientTransportSpec {
            backend: ClientTransportBackend::WebsocketAndSse,
            heartbeat_seconds: Some(20),
        },
        distributed_cache: InfraBackendSpec {
            backend: InfraBackendKind::Postgres,
            endpoint: None,
            auth_file: None,
        },
        presence_store: InfraBackendSpec {
            backend: InfraBackendKind::Postgres,
            endpoint: None,
            auth_file: None,
        },
        outbox_queue: OutboxQueueSpec {
            backend: OutboxQueueBackend::Postgres,
            endpoint: None,
            auth_file: None,
        },
        lease_coordinator: InfraBackendSpec {
            backend: InfraBackendKind::Postgres,
            endpoint: None,
            auth_file: None,
        },
    }
}

fn sample_ha_instance() -> SuyoriInstance {
    let mut roles = BTreeMap::new();
    roles.insert(
        "operator".to_owned(),
        RbacRoleSpec {
            ops_read: Some(true),
            multi_profile: Some(true),
            max_profiles: Some(5),
            watch_together_host: Some(true),
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: Some("direct_first".to_owned()),
        },
    );
    roles.insert(
        "member".to_owned(),
        RbacRoleSpec {
            ops_read: Some(false),
            multi_profile: Some(false),
            max_profiles: Some(1),
            watch_together_host: Some(true),
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: Some("direct_first".to_owned()),
        },
    );

    let mut group_mappings = BTreeMap::new();
    group_mappings.insert("suyori_admins".to_owned(), vec!["operator".to_owned()]);
    group_mappings.insert("suyori_users".to_owned(), vec!["member".to_owned()]);

    let mut ranking_profiles = BTreeMap::new();
    ranking_profiles.insert(
        "default_direct".to_owned(),
        RankingProfileSpec {
            cached_only: Some(true),
            max_size_bytes: Some(21_474_836_480),
            allowed_protocols: vec![
                AllowedProtocol::StoragePath,
                AllowedProtocol::HttpDirect,
                AllowedProtocol::UsenetNzb,
                AllowedProtocol::Bittorrent,
            ],
            rule_packs: vec!["balanced_archival".to_owned()],
            signal_weights: BTreeMap::from([
                ("verified_hash".to_owned(), 5000),
                ("dual_audio".to_owned(), 500),
            ]),
        },
    );

    let mut delivery_policies = BTreeMap::new();
    delivery_policies.insert(
        "direct_first".to_owned(),
        DeliveryPolicySpec {
            prefer_direct_redirect: Some(true),
            allow_lossless_remux: Some(true),
            allow_audio_transcode: Some(true),
            allow_video_transcode: Some(false),
            preserve_ass_subtitles: Some(true),
            preserve_embedded_fonts: Some(true),
            preserve_chapters: Some(true),
            preserve_hdr_metadata: Some(true),
            preferred_hw_accel: vec![HwAccelKind::None],
            max_concurrent_transforms: Some(2),
        },
    );

    let mut instance = SuyoriInstance::new(
        "prod",
        SuyoriInstanceSpec {
            replicas: 3,
            image: suyori_operator::crds::DEFAULT_CORE_IMAGE.to_owned(),
            ha_mode: true,
            hot_reload: Some(true),
            otel_endpoint: Some("http://otel-collector.monitoring.svc:4317".to_owned()),
            postgres_secret_ref: PostgresSecretRef {
                name: "suyori-prod-postgres".to_owned(),
                dsn_key: "dsn".to_owned(),
                max_connections: Some(40),
                tls_mode: Some(PostgresTlsMode::VerifyFull),
            },
            security_secret_ref: SecuritySecretRef {
                name: "suyori-prod-security".to_owned(),
                token_encryption_key: "token-kek".to_owned(),
                session_signing_key: "session-signing-key".to_owned(),
            },
            infrastructure: ha_infrastructure(),
            ops_port: 9090,
            public_port: 8080,
            identity: Some(IdentitySpec {
                default_provider_plugin_id: Some("identity_oidc".to_owned()),
                self_service_tracker_oauth: Some(true),
                rbac: Some(RbacSpec {
                    roles,
                    group_mappings,
                }),
            }),
            metadata: Some(MetadataSpec {
                cache_ttl_seconds: Some(86_400),
                stale_while_revalidate_seconds: Some(604_800),
                domain_precedence: Some(DomainPrecedenceSpec {
                    anime: Some(MetadataPrecedenceSpec {
                        titles: vec!["metadata_anilist".to_owned()],
                        synopses: vec!["metadata_anilist".to_owned()],
                        episodes: vec!["metadata_anilist".to_owned()],
                        relations: vec!["metadata_anilist".to_owned()],
                        artwork: vec!["metadata_anilist".to_owned()],
                    }),
                    show: None,
                    movie: None,
                }),
            }),
            library_sync: Some(LibrarySyncSpec {
                poll_interval_seconds: Some(300),
                trackers: vec![TrackerSyncSpec {
                    plugin_id: "library_anilist".to_owned(),
                    domains: vec![MediaDomain::Anime],
                    sync_role: TrackerSyncRole::Bidirectional,
                    conflict_policy: Some(TrackerConflictPolicy::NonRegressiveMerge),
                    unsupported_status_strategy: Some(UnsupportedStatusStrategy::SkipStatusPush),
                    status_fallback_map: BTreeMap::new(),
                }],
            }),
            ranking_profiles,
            delivery_policies,
        },
    );
    instance.metadata = ObjectMeta {
        name: Some("prod".to_owned()),
        namespace: Some("suyori".to_owned()),
        uid: Some("11111111-2222-3333-4444-555555555555".to_owned()),
        ..ObjectMeta::default()
    };
    instance
}

fn sample_plugins() -> Vec<SuyoriPlugin> {
    let oidc = SuyoriPlugin {
        metadata: ObjectMeta {
            name: Some("prod-oidc".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriPluginSpec {
            instance_ref: "prod".to_owned(),
            plugin_id: "identity_oidc".to_owned(),
            endpoint: "http://suyori-plugin-runner.suyori.svc:50051".to_owned(),
            categories: vec![PluginCategory::Identity],
            enabled: true,
            timeout_ms: Some(5000),
            max_concurrency: Some(8),
            circuit_breaker: Some(CircuitBreakerSpec {
                failure_threshold: Some(5),
                cooldown_seconds: Some(60),
            }),
            secret_files: BTreeMap::from([(
                "client_secret".to_owned(),
                "file:///run/secrets/oidc/client-secret".to_owned(),
            )]),
            config: Some(PluginOpaqueConfig(BTreeMap::from([
                ("issuer_url".to_owned(), json!("https://id.example.org")),
                ("client_id".to_owned(), json!("suyori")),
            ]))),
        },
    };

    let library = SuyoriPlugin {
        metadata: ObjectMeta {
            name: Some("prod-library".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriPluginSpec {
            instance_ref: "prod".to_owned(),
            plugin_id: "library_anilist".to_owned(),
            endpoint: "http://suyori-plugin-runner.suyori.svc:50051".to_owned(),
            categories: vec![PluginCategory::Library],
            enabled: true,
            timeout_ms: Some(8000),
            max_concurrency: Some(4),
            circuit_breaker: None,
            secret_files: BTreeMap::new(),
            config: None,
        },
    };

    let metadata = SuyoriPlugin {
        metadata: ObjectMeta {
            name: Some("prod-metadata".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriPluginSpec {
            instance_ref: "prod".to_owned(),
            plugin_id: "metadata_anilist".to_owned(),
            endpoint: "http://suyori-plugin-runner.suyori.svc:50051".to_owned(),
            categories: vec![
                PluginCategory::Metadata,
                PluginCategory::Catalog,
                PluginCategory::Recommendation,
            ],
            enabled: true,
            timeout_ms: Some(8000),
            max_concurrency: None,
            circuit_breaker: None,
            secret_files: BTreeMap::new(),
            config: None,
        },
    };

    let other_instance_plugin = SuyoriPlugin {
        metadata: ObjectMeta {
            name: Some("staging-storage".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriPluginSpec {
            instance_ref: "staging".to_owned(),
            plugin_id: "storage_staging".to_owned(),
            endpoint: "http://staging-storage.suyori.svc:50051".to_owned(),
            categories: vec![PluginCategory::Storage],
            enabled: true,
            timeout_ms: Some(5000),
            max_concurrency: None,
            circuit_breaker: None,
            secret_files: BTreeMap::new(),
            config: None,
        },
    };

    vec![metadata, other_instance_plugin, oidc, library]
}

fn sample_smart_views() -> Vec<SuyoriSmartView> {
    vec![SuyoriSmartView {
        metadata: ObjectMeta {
            name: Some("prod-home-views".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriSmartViewSpec {
            instance_ref: "prod".to_owned(),
            views: vec![
                SmartViewDefinition {
                    id: "continue_watching".to_owned(),
                    title: "Continue Watching".to_owned(),
                    domain: SmartViewDomain::Mixed,
                    uses: vec![SmartViewUse::Home],
                    builtin: Some(SmartViewBuiltin::ContinueWatching),
                    base_catalog_ref: None,
                    base_view_ref: None,
                    filter: None,
                    scoring: Vec::new(),
                    sort: vec![SmartViewSortRule {
                        by: SmartViewSortField::LibraryLastWatchedAt,
                        direction: SortDirection::Desc,
                    }],
                    deduplicate_by: None,
                    limit: Some(25),
                },
                SmartViewDefinition {
                    id: "missed_sequels_anime".to_owned(),
                    title: "Sequels You Missed".to_owned(),
                    domain: SmartViewDomain::Anime,
                    uses: vec![
                        SmartViewUse::Home,
                        SmartViewUse::Discovery,
                        SmartViewUse::Notification,
                    ],
                    builtin: Some(SmartViewBuiltin::MissedSequels),
                    base_catalog_ref: None,
                    base_view_ref: None,
                    filter: Some(Predicate::All {
                        all: vec![
                            Predicate::Field {
                                field: PredicateField::MediaDomain,
                                op: PredicateOp::Eq,
                                value: Some(json!("anime")),
                            },
                            Predicate::Not {
                                not: Box::new(Predicate::Field {
                                    field: PredicateField::LibraryInLibrary,
                                    op: PredicateOp::Eq,
                                    value: Some(json!(true)),
                                }),
                            },
                            Predicate::RelationExists {
                                relation_exists: RelationExistsPredicate {
                                    relation_type: RelationType::Prequel,
                                    max_depth: Some(1),
                                    where_clause: Box::new(Predicate::Field {
                                        field: PredicateField::LibraryStatus,
                                        op: PredicateOp::Eq,
                                        value: Some(json!("completed")),
                                    }),
                                },
                            },
                        ],
                    }),
                    scoring: vec![SmartViewScoringRule {
                        when: Predicate::Field {
                            field: PredicateField::MediaCommunityScore,
                            op: PredicateOp::Gte,
                            value: Some(json!(75)),
                        },
                        weight: 15.0,
                    }],
                    sort: vec![SmartViewSortRule {
                        by: SmartViewSortField::ComputedScore,
                        direction: SortDirection::Desc,
                    }],
                    deduplicate_by: Some(DeduplicateBy::CanonicalId),
                    limit: Some(30),
                },
            ],
        },
    }]
}

fn sample_shelf_layouts() -> Vec<SuyoriShelfLayout> {
    vec![SuyoriShelfLayout {
        metadata: ObjectMeta {
            name: Some("prod-home-shelves".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriShelfLayoutSpec {
            instance_ref: "prod".to_owned(),
            policy: ShelfPolicySpec {
                allow_profile_overrides: true,
                locked_shelf_ids: vec!["home_continue_watching".to_owned()],
            },
            layouts: vec![
                ShelfPlacementLayoutSpec {
                    placement: ShelfPlacement::Home,
                    shelves: vec![
                        ShelfDefinitionSpec {
                            id: "home_continue_watching".to_owned(),
                            title: "Continue Watching".to_owned(),
                            source: ShelfSourceSpec::SmartViewRef {
                                smart_view_ref: "continue_watching".to_owned(),
                            },
                            max_items: Some(20),
                            exclude_items_from_shelves: Vec::new(),
                            visible_to_roles: Vec::new(),
                            empty_behavior: Some(EmptyBehavior::Hide),
                            degraded_behavior: Some(DegradedBehavior::ServeStale),
                        },
                        ShelfDefinitionSpec {
                            id: "home_missed_sequels".to_owned(),
                            title: "Sequels You Missed".to_owned(),
                            source: ShelfSourceSpec::SmartViewRef {
                                smart_view_ref: "missed_sequels_anime".to_owned(),
                            },
                            max_items: Some(20),
                            exclude_items_from_shelves: vec!["home_continue_watching".to_owned()],
                            visible_to_roles: vec!["operator".to_owned(), "member".to_owned()],
                            empty_behavior: Some(EmptyBehavior::Hide),
                            degraded_behavior: Some(DegradedBehavior::Hide),
                        },
                    ],
                },
                ShelfPlacementLayoutSpec {
                    placement: ShelfPlacement::Discover,
                    shelves: vec![ShelfDefinitionSpec {
                        id: "discover_trending".to_owned(),
                        title: "Trending".to_owned(),
                        source: ShelfSourceSpec::CatalogRef {
                            catalog_ref: "anime_trending".to_owned(),
                        },
                        max_items: Some(25),
                        exclude_items_from_shelves: Vec::new(),
                        visible_to_roles: Vec::new(),
                        empty_behavior: Some(EmptyBehavior::ShowEmpty),
                        degraded_behavior: Some(DegradedBehavior::ServeStale),
                    }],
                },
            ],
        },
    }]
}

fn contains_key_recursively(value: &Value, target_key: &str) -> bool {
    match value {
        Value::Object(map) => {
            if map.contains_key(target_key) {
                return true;
            }
            map.values()
                .any(|child| contains_key_recursively(child, target_key))
        }
        Value::Array(items) => items
            .iter()
            .any(|child| contains_key_recursively(child, target_key)),
        _ => false,
    }
}

#[test]
fn generates_all_four_crds_with_valid_structural_schemas() {
    let crds = all_crds();
    assert_eq!(crds.len(), 4);

    let yaml = render_crds_yaml().expect("CRD YAML generation should succeed");
    let docs: Vec<&str> = yaml
        .split("\n---\n")
        .filter(|doc| !doc.trim().is_empty())
        .collect();
    assert_eq!(docs.len(), 4, "expected 4 YAML documents separated by ---");

    let mut kinds = Vec::new();
    for doc in docs {
        let parsed: Value = serde_norway::from_str(doc).expect("valid YAML CRD document");
        assert_eq!(
            parsed.get("apiVersion").and_then(Value::as_str),
            Some("apiextensions.k8s.io/v1")
        );
        assert_eq!(
            parsed.get("kind").and_then(Value::as_str),
            Some("CustomResourceDefinition")
        );
        assert_eq!(
            parsed.pointer("/spec/group").and_then(Value::as_str),
            Some("suyori.io")
        );
        assert_eq!(
            parsed.pointer("/spec/scope").and_then(Value::as_str),
            Some("Namespaced")
        );
        let crd_kind = parsed
            .pointer("/spec/names/kind")
            .and_then(Value::as_str)
            .expect("CRD kind present")
            .to_owned();
        let v1alpha1 = parsed
            .pointer("/spec/versions/0")
            .expect("v1alpha1 version present");
        assert_eq!(
            v1alpha1.get("name").and_then(Value::as_str),
            Some("v1alpha1")
        );

        let schema = v1alpha1
            .pointer("/schema/openAPIV3Schema")
            .expect("openAPIV3Schema present");
        assert!(
            !contains_key_recursively(schema, "$ref"),
            "CRD {crd_kind} openAPIV3Schema must not contain $ref (Kubernetes structural schema requirement)"
        );
        assert!(
            !contains_key_recursively(schema, "$defs"),
            "CRD {crd_kind} openAPIV3Schema must not contain $defs"
        );

        if crd_kind == "SuyoriInstance" {
            assert!(
                v1alpha1.pointer("/subresources/status").is_some(),
                "SuyoriInstance must enable status subresource"
            );
        }

        kinds.push(crd_kind);
    }

    assert_eq!(
        kinds,
        vec![
            "SuyoriInstance",
            "SuyoriPlugin",
            "SuyoriSmartView",
            "SuyoriShelfLayout"
        ]
    );
}

#[test]
fn compiles_full_ha_instance_and_verifies_security_and_isolation() {
    let instance = sample_ha_instance();
    let plugins = sample_plugins();
    let smart_views = sample_smart_views();
    let shelf_layouts = sample_shelf_layouts();

    let compiled = compile_instance(&instance, &plugins, &smart_views, &shelf_layouts)
        .expect("HA SuyoriInstance compilation should succeed");

    // 1. Every compiled YAML passes canonical Draft 2020-12 JSON Schema validation.
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("config.yaml must pass config.schema.json");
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

    // Verify plugin filtering excluded unrelated instance's plugin.
    let cfg_doc: Value = serde_norway::from_str(&compiled.config_yaml).expect("valid YAML");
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

    let ops_rule = ingress_rules
        .iter()
        .find(|rule| {
            rule.ports
                .as_ref()
                .is_some_and(|ports| ports.iter().any(|p| p.port == Some(IntOrString::Int(9090))))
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

    let smart_views = sample_smart_views();
    let shelf_layouts = sample_shelf_layouts();

    let first = compile_instance(&instance, &plugins, &smart_views, &shelf_layouts)
        .expect("first compile succeeds");
    let second = compile_instance(&instance, &reversed_plugins, &smart_views, &shelf_layouts)
        .expect("second compile succeeds");

    assert_eq!(first.config_sha256, second.config_sha256);
    assert_eq!(first.config_yaml, second.config_yaml);

    let mut modified_plugins = plugins;
    modified_plugins[0].spec.timeout_ms = Some(15_000);
    let third = compile_instance(&instance, &modified_plugins, &smart_views, &shelf_layouts)
        .expect("modified compile succeeds");
    assert_ne!(first.config_sha256, third.config_sha256);
}

#[test]
fn ha_mode_rejects_in_memory_backends_fail_fast() {
    type InfraMutator = fn(&mut InfrastructureSpec);
    let subsystems: [(&str, InfraMutator); 4] = [
        ("event_bus", |infra| {
            infra.event_bus.backend = InfraBackendKind::InMemory;
        }),
        ("distributed_cache", |infra| {
            infra.distributed_cache.backend = InfraBackendKind::InMemory;
        }),
        ("presence_store", |infra| {
            infra.presence_store.backend = InfraBackendKind::InMemory;
        }),
        ("lease_coordinator", |infra| {
            infra.lease_coordinator.backend = InfraBackendKind::InMemory;
        }),
    ];

    for (name, mutate) in subsystems {
        let mut instance = sample_ha_instance();
        instance.spec.ha_mode = true;
        mutate(&mut instance.spec.infrastructure);

        let err = compile_instance(&instance, &[], &[], &[])
            .expect_err("ha_mode=true must reject in_memory backend");
        match err {
            OperatorError::HaTopologyViolation { violations } => {
                assert!(
                    violations
                        .iter()
                        .any(|v| v.contains("in_memory") && v.contains(name)),
                    "expected violation mentioning {name}, got: {violations:?}"
                );
            }
            other => panic!("expected HaTopologyViolation for {name}, got: {other:?}"),
        }
    }

    // Single-node mode (ha_mode=false) permits in_memory backends cleanly.
    let mut single_node = sample_ha_instance();
    single_node.spec.ha_mode = false;
    single_node.spec.replicas = 1;
    single_node.spec.infrastructure.event_bus.backend = InfraBackendKind::InMemory;
    single_node.spec.infrastructure.distributed_cache.backend = InfraBackendKind::InMemory;
    single_node.spec.infrastructure.presence_store.backend = InfraBackendKind::InMemory;
    single_node.spec.infrastructure.lease_coordinator.backend = InfraBackendKind::InMemory;

    let compiled = compile_instance(&single_node, &[], &[], &[])
        .expect("ha_mode=false should allow in_memory backends");
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("single-node config.yaml must pass config.schema.json");
}

#[test]
fn rejects_external_backends_without_endpoint_and_accepts_with_endpoint() {
    let mut missing_ep = sample_ha_instance();
    missing_ep.spec.infrastructure.distributed_cache = InfraBackendSpec {
        backend: InfraBackendKind::Valkey,
        endpoint: None,
        auth_file: None,
    };
    missing_ep.spec.infrastructure.outbox_queue = OutboxQueueSpec {
        backend: OutboxQueueBackend::Nats,
        endpoint: Some("   ".to_owned()),
        auth_file: None,
    };

    let err = compile_instance(&missing_ep, &[], &[], &[])
        .expect_err("external backends without endpoints must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));
    let msg = err.to_string();
    assert!(msg.contains("distributed_cache"));
    assert!(msg.contains("outbox_queue"));

    let mut with_ep = missing_ep;
    with_ep.spec.infrastructure.distributed_cache.endpoint =
        Some("rediss://valkey.suyori.svc:6379".to_owned());
    with_ep.spec.infrastructure.outbox_queue.endpoint =
        Some("nats://nats.suyori.svc:4222".to_owned());

    let compiled = compile_instance(&with_ep, &[], &[], &[])
        .expect("external backends with endpoints should compile cleanly");
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("config.yaml with valkey/nats endpoints must pass schema validation");
}

#[test]
fn rejects_schema_semantic_and_port_violations() {
    let instance = sample_ha_instance();

    // 1. Invalid plugin_id violates Draft 2020-12 identifier pattern.
    let bad_plugin = SuyoriPlugin {
        metadata: ObjectMeta {
            name: Some("bad-plugin".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriPluginSpec {
            instance_ref: "prod".to_owned(),
            plugin_id: "INVALID_UPPERCASE!".to_owned(),
            endpoint: "http://plugin.suyori.svc:50051".to_owned(),
            categories: vec![PluginCategory::Storage],
            enabled: true,
            timeout_ms: Some(5000),
            max_concurrency: None,
            circuit_breaker: None,
            secret_files: BTreeMap::new(),
            config: None,
        },
    };
    let err = compile_instance(&instance, &[bad_plugin], &[], &[])
        .expect_err("invalid plugin_id must fail JSON Schema validation");
    assert!(matches!(err, OperatorError::SchemaValidationFailed { .. }));

    // 2. Duplicate plugin IDs fail fast.
    let mut dup_plugins = sample_plugins();
    let dup = dup_plugins[0].clone();
    dup_plugins.push(dup);
    let err = compile_instance(&instance, &dup_plugins, &[], &[])
        .expect_err("duplicate plugin IDs must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    // 3. Colliding ports fail fast.
    let mut bad_ports = sample_ha_instance();
    bad_ports.spec.public_port = 8080;
    bad_ports.spec.ops_port = 8080;
    let err = compile_instance(&bad_ports, &[], &[], &[])
        .expect_err("colliding public and ops ports must be rejected");
    assert!(matches!(err, OperatorError::InvalidPorts { .. }));

    // 4. Secret key path traversal fails fast.
    let mut traversal = sample_ha_instance();
    traversal.spec.postgres_secret_ref.dsn_key = "../etc/shadow".to_owned();
    let err = compile_instance(&traversal, &[], &[], &[])
        .expect_err("secret key path traversal must be rejected");
    assert!(matches!(err, OperatorError::InvalidInstance(_)));

    // 5. Duplicate smart view IDs fail fast.
    let mut dup_views = sample_smart_views();
    let cloned_view = dup_views[0].spec.views[0].clone();
    dup_views[0].spec.views.push(cloned_view);
    let err = compile_instance(&instance, &[], &dup_views, &[])
        .expect_err("duplicate SmartView IDs must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    // 6. Duplicate shelf placements fail fast.
    let mut dup_shelves = sample_shelf_layouts();
    let cloned_layout = dup_shelves[0].spec.layouts[0].clone();
    dup_shelves[0].spec.layouts.push(cloned_layout);
    let err = compile_instance(&instance, &[], &[], &dup_shelves)
        .expect_err("duplicate shelf placements must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));
}

#[test]
fn embedded_catalog_bundle_schema_validates_and_rejects() {
    let valid_catalog = r#"
apiVersion: suyori.io/v1
kind: CatalogBundle
catalogs:
  - id: anime_trending
    title: "Trending Anime"
    domain: anime
    source:
      type: plugin_catalog
      plugin_id: metadata_anilist
      remote_catalog_id: trending
"#;
    validate_yaml_document(SchemaKind::CatalogBundle, valid_catalog)
        .expect("valid CatalogBundle must pass embedded catalog-bundle.schema.json");

    let invalid_catalog = r#"
apiVersion: suyori.io/v1
kind: CatalogBundle
catalogs: []
"#;
    let err = validate_yaml_document(SchemaKind::CatalogBundle, invalid_catalog)
        .expect_err("empty catalogs array must fail catalog-bundle.schema.json");
    assert!(matches!(err, OperatorError::SchemaValidationFailed { .. }));
}

#[test]
fn cli_crds_subcommand_prints_all_four_crds() {
    let output = Command::new(env!("CARGO_BIN_EXE_suyori-operator"))
        .arg("crds")
        .output()
        .expect("running suyori-operator crds binary");

    assert!(
        output.status.success(),
        "suyori-operator crds exited with status {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    assert!(stdout.contains("kind: CustomResourceDefinition"));
    assert!(stdout.contains("kind: SuyoriInstance"));
    assert!(stdout.contains("kind: SuyoriPlugin"));
    assert!(stdout.contains("kind: SuyoriSmartView"));
    assert!(stdout.contains("kind: SuyoriShelfLayout"));
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    content_type: Option<String>,
    body: Value,
}

async fn spawn_mock_k8s_api(
    instance: SuyoriInstance,
    plugins: Vec<SuyoriPlugin>,
    smart_views: Vec<SuyoriSmartView>,
    shelf_layouts: Vec<SuyoriShelfLayout>,
    ready_replicas: i32,
) -> (
    http::Uri,
    Arc<Mutex<Vec<RecordedRequest>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock API");
    let addr = listener.local_addr().expect("mock API local_addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);

    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_len: usize = 0;

            while let Ok(n) = stream.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let end = pos + 4;
                    header_end = Some(end);
                    let headers_str = String::from_utf8_lossy(&raw[..pos]);
                    for line in headers_str.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_len
                {
                    break;
                }
            }

            let Some(end) = header_end else {
                continue;
            };
            let head = String::from_utf8_lossy(&raw[..end - 4]).to_string();
            let mut lines = head.lines();
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_owned();
            let target = parts.next().unwrap_or("").to_owned();
            let mut content_type = None;
            for line in lines {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-type")
                {
                    content_type = Some(v.trim().to_owned());
                }
            }

            let body_bytes = &raw[end..(end + content_len).min(raw.len())];
            let body_json: Value = if body_bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(body_bytes).unwrap_or(Value::Null)
            };

            let path = target.split('?').next().unwrap_or("");
            let response_json = if method == "GET" && path.ends_with("/suyoriplugins") {
                json!({
                    "apiVersion": "suyori.io/v1alpha1",
                    "kind": "SuyoriPluginList",
                    "metadata": {},
                    "items": plugins,
                })
            } else if method == "GET" && path.ends_with("/suyorismartviews") {
                json!({
                    "apiVersion": "suyori.io/v1alpha1",
                    "kind": "SuyoriSmartViewList",
                    "metadata": {},
                    "items": smart_views,
                })
            } else if method == "GET" && path.ends_with("/suyorishelflayouts") {
                json!({
                    "apiVersion": "suyori.io/v1alpha1",
                    "kind": "SuyoriShelfLayoutList",
                    "metadata": {},
                    "items": shelf_layouts,
                })
            } else if method == "PATCH" && path.contains("/deployments/") {
                let mut patched = body_json.clone();
                if let Some(obj) = patched.as_object_mut() {
                    obj.insert(
                        "status".to_owned(),
                        json!({ "readyReplicas": ready_replicas }),
                    );
                }
                patched
            } else if method == "PATCH" && path.ends_with("/status") {
                let mut inst_val = serde_json::to_value(&instance).expect("serialize instance");
                if let (Some(obj), Some(status)) =
                    (inst_val.as_object_mut(), body_json.get("status").cloned())
                {
                    obj.insert("status".to_owned(), status);
                }
                inst_val
            } else {
                body_json.clone()
            };

            recorded_clone
                .lock()
                .expect("record request")
                .push(RecordedRequest {
                    method,
                    target,
                    content_type,
                    body: body_json,
                });

            let resp_body = serde_json::to_vec(&response_json).expect("encode JSON response");
            let resp_head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body.len()
            );
            let _ = stream.write_all(resp_head.as_bytes()).await;
            let _ = stream.write_all(&resp_body).await;
            let _ = stream.shutdown().await;
        }
    });

    let uri: http::Uri = format!("http://{addr}")
        .parse()
        .expect("parse loopback URI");
    (uri, recorded, handle)
}

#[tokio::test]
async fn reconciler_applies_all_resources_via_ssa_and_patches_ready_status() {
    let instance = sample_ha_instance();
    let plugins = sample_plugins();
    let smart_views = sample_smart_views();
    let shelf_layouts = sample_shelf_layouts();

    let (uri, recorded, server_task) =
        spawn_mock_k8s_api(instance.clone(), plugins, smart_views, shelf_layouts, 3).await;
    let client = kube::Client::try_from(kube::Config::new(uri)).expect("build mock kube Client");

    let action = reconcile(Arc::new(instance), Arc::new(ReconcileContext::new(client)))
        .await
        .expect("reconcile should succeed against mock K8s API");
    assert_eq!(
        action,
        kube::runtime::controller::Action::requeue(
            suyori_operator::reconciler::DEFAULT_REQUEUE_SUCCESS
        )
    );

    server_task.abort();

    let requests = recorded.lock().expect("read recorded requests");
    let patches: Vec<&RecordedRequest> = requests.iter().filter(|r| r.method == "PATCH").collect();
    assert_eq!(
        patches.len(),
        6,
        "expected 5 SSA resource patches + 1 status patch"
    );

    for patch in &patches {
        assert!(
            patch
                .target
                .contains(&format!("fieldManager={FIELD_MANAGER}")),
            "SSA patch missing fieldManager: {}",
            patch.target
        );
        assert!(
            patch.target.contains("force=true"),
            "SSA patch missing force=true: {}",
            patch.target
        );
        assert_eq!(
            patch.content_type.as_deref(),
            Some("application/apply-patch+yaml")
        );
    }

    let paths: Vec<&str> = patches
        .iter()
        .map(|p| p.target.split('?').next().unwrap_or(""))
        .collect();
    assert_eq!(
        paths,
        vec![
            "/api/v1/namespaces/suyori/configmaps/suyori-prod-config",
            "/apis/apps/v1/namespaces/suyori/deployments/suyori-prod-core",
            "/api/v1/namespaces/suyori/services/suyori-prod-public",
            "/api/v1/namespaces/suyori/services/suyori-prod-ops",
            "/apis/networking.k8s.io/v1/namespaces/suyori/networkpolicies/suyori-prod-ops-isolation",
            "/apis/suyori.io/v1alpha1/namespaces/suyori/suyoriinstances/prod/status",
        ]
    );

    let status_patch = &patches[5].body;
    assert_eq!(
        status_patch
            .pointer("/status/phase")
            .and_then(Value::as_str),
        Some("Ready")
    );
    assert_eq!(
        status_patch
            .pointer("/status/ready_replicas")
            .and_then(Value::as_i64),
        Some(3)
    );
    let sha = status_patch
        .pointer("/status/config_sha256")
        .and_then(Value::as_str)
        .expect("config_sha256 in status");
    assert_eq!(sha.len(), 64);
}

#[tokio::test]
async fn reconciler_patches_invalid_config_status_without_applying_workloads() {
    let mut bad_instance = sample_ha_instance();
    bad_instance.spec.ha_mode = true;
    bad_instance.spec.infrastructure.event_bus.backend = InfraBackendKind::InMemory;

    let (uri, recorded, server_task) =
        spawn_mock_k8s_api(bad_instance.clone(), vec![], vec![], vec![], 0).await;
    let client = kube::Client::try_from(kube::Config::new(uri)).expect("build mock kube Client");

    let err = reconcile(
        Arc::new(bad_instance),
        Arc::new(ReconcileContext::new(client)),
    )
    .await
    .expect_err("HA violation must fail reconcile");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    server_task.abort();

    let requests = recorded.lock().expect("read recorded requests");
    let patches: Vec<&RecordedRequest> = requests.iter().filter(|r| r.method == "PATCH").collect();
    assert_eq!(
        patches.len(),
        1,
        "only the status patch should be sent when validation fails"
    );
    assert_eq!(
        patches[0].target.split('?').next(),
        Some("/apis/suyori.io/v1alpha1/namespaces/suyori/suyoriinstances/prod/status")
    );
    assert_eq!(
        patches[0]
            .body
            .pointer("/status/phase")
            .and_then(Value::as_str),
        Some("InvalidConfig")
    );
    assert!(
        patches[0]
            .body
            .pointer("/status/message")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("in_memory"))
    );
}
