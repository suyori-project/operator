//! Rejected configurations and representative catalog validation.
use super::*;

#[test]
fn yaml_parse_errors_omit_input_paths() {
    let malformed = "sample_profile_marker:\n  ? [sample_group_marker]\n  : invalid\n";
    let error = validate_yaml_document(SchemaKind::ServerConfig, malformed)
        .expect_err("a list cannot be a JSON object key");
    assert!(matches!(error, OperatorError::Yaml(_)));
    for diagnostic in [error.to_string(), format!("{error:?}")] {
        assert!(diagnostic.contains("config.yaml at line 2, column 5"));
        assert!(!diagnostic.contains("sample_profile_marker"));
        assert!(!diagnostic.contains("sample_group_marker"));
    }
}

#[test]
fn duplicate_identifier_diagnostics_omit_input_values() {
    let instance = sample_ha_instance();
    let marker = "sample_id_marker";
    let mut plugins = sample_plugins();
    for plugin in &mut plugins {
        plugin.spec.plugin_id = marker.into();
    }
    let mut catalogs = sample_catalogs();
    for catalog in &mut catalogs[0].spec.catalogs[..2] {
        catalog.id = marker.into();
    }
    let mut views = sample_smart_views();
    for view in &mut views[0].spec.views[..2] {
        view.id = marker.into();
    }
    let mut shelves = sample_shelf_layouts();
    for shelf in &mut shelves[0].spec.layouts[0].shelves[..2] {
        shelf.id = marker.into();
    }
    for result in [
        compile_instance(&instance, &plugins, &[], &[], &[]),
        compile_instance(&instance, &[], &catalogs, &[], &[]),
        compile_instance(&instance, &[], &[], &views, &[]),
        compile_instance(&instance, &[], &[], &[], &shelves),
    ] {
        let Err(error) = result else {
            panic!("accepted a duplicate identifier");
        };
        assert!(matches!(error, OperatorError::HaTopologyViolation { .. }));
        for diagnostic in [error.to_string(), format!("{error:?}")] {
            assert!(diagnostic.contains("duplicate"));
            assert!(!diagnostic.contains(marker));
        }
    }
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

        let err = compile_instance(&instance, &[], &[], &[], &[])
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

    let compiled = compile_instance(&single_node, &[], &[], &[], &[])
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

    let err = compile_instance(&missing_ep, &[], &[], &[], &[])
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

    let compiled = compile_instance(&with_ep, &[], &[], &[], &[])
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
    let err = compile_instance(&instance, &[bad_plugin], &[], &[], &[])
        .expect_err("invalid plugin_id must fail JSON Schema validation");
    assert!(matches!(err, OperatorError::SchemaValidationFailed { .. }));

    // 2. Duplicate plugin IDs fail fast.
    let mut dup_plugins = sample_plugins();
    let dup = dup_plugins[0].clone();
    dup_plugins.push(dup);
    let err = compile_instance(&instance, &dup_plugins, &[], &[], &[])
        .expect_err("duplicate plugin IDs must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    // 3. Colliding ports fail fast.
    let mut bad_ports = sample_ha_instance();
    bad_ports.spec.public_port = 8080;
    bad_ports.spec.ops_port = 8080;
    let err = compile_instance(&bad_ports, &[], &[], &[], &[])
        .expect_err("colliding public and ops ports must be rejected");
    assert!(matches!(err, OperatorError::InvalidPorts { .. }));

    // 4. Secret key path traversal fails fast.
    let mut traversal = sample_ha_instance();
    traversal.spec.postgres_secret_ref.dsn_key = "../etc/shadow".to_owned();
    let err = compile_instance(&traversal, &[], &[], &[], &[])
        .expect_err("secret key path traversal must be rejected");
    assert!(matches!(err, OperatorError::InvalidInstance(_)));

    // 5. Duplicate catalog IDs fail fast.
    let mut dup_catalogs = sample_catalogs();
    let cloned_catalog = dup_catalogs[0].spec.catalogs[0].clone();
    dup_catalogs[0].spec.catalogs.push(cloned_catalog);
    let err = compile_instance(&instance, &[], &dup_catalogs, &[], &[])
        .expect_err("duplicate catalog IDs must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    // 6. Duplicate smart view IDs fail fast.
    let mut dup_views = sample_smart_views();
    let cloned_view = dup_views[0].spec.views[0].clone();
    dup_views[0].spec.views.push(cloned_view);
    let err = compile_instance(&instance, &[], &[], &dup_views, &[])
        .expect_err("duplicate SmartView IDs must be rejected");
    assert!(matches!(err, OperatorError::HaTopologyViolation { .. }));

    // 7. Duplicate shelf placements fail fast.
    let mut dup_shelves = sample_shelf_layouts();
    let cloned_layout = dup_shelves[0].spec.layouts[0].clone();
    dup_shelves[0].spec.layouts.push(cloned_layout);
    let err = compile_instance(&instance, &[], &[], &[], &dup_shelves)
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
