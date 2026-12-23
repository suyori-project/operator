//! Shared instance, infrastructure and plugin fixtures.
use super::*;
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

pub(super) fn sample_ha_instance() -> SuyoriInstance {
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
            ..Default::default()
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
            max_video_bitrate_kbps: None,
            max_failover_attempts: None,
            resolution_deadline_ms: None,
        },
    );

    let mut instance = SuyoriInstance::new(
        "prod",
        SuyoriInstanceSpec {
            replicas: 3,
            resources: Default::default(),
            image: suyori_operator::crds::DEFAULT_CORE_IMAGE.to_owned(),
            ha_mode: true,
            ops_auth_required: None,
            hot_reload: Some(true),
            otel_endpoint: Some("http://otel-collector.monitoring.svc:4317".to_owned()),
            cors_allowed_origins: Vec::new(),
            cookie_secure: None,
            postgres_secret_ref: PostgresSecretRef {
                name: "suyori-prod-postgres".to_owned(),
                dsn_key: "dsn".to_owned(),
                ca_key: None,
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
                scim_bearer_token_file: None,
                default_provider_plugin_id: Some("identity_oidc".to_owned()),
                self_service_tracker_oauth: Some(true),
                provisioning_mode: None,
                session_ttl_seconds: None,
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
                        numbering: Vec::new(),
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
            profile_policy_overrides: BTreeMap::new(),
            client_variants: Vec::new(),
            prewarm_threshold_percent: None,
            media_relay: None,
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

pub(super) fn sample_plugins() -> Vec<SuyoriPlugin> {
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
