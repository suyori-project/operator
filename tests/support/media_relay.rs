//! Tests for managed `media-relay` Deployment, Services, NetworkPolicy, optional HPA,
//! `config.schema.json` v1.1.0 parity, and validation invariants.
use super::*;
use suyori_operator::compiler::MEDIA_RELAY_SECRET_MOUNT_PATH;

fn sample_media_relay() -> MediaRelaySpec {
    MediaRelaySpec {
        image: "ghcr.io/suyori-project/media-relay:v1.1.0".to_owned(),
        replicas: 2,
        resources: Default::default(),
        port: 8082,
        control_port: 9091,
        public_base_url: "https://media.example.org/media".to_owned(),
        internal_base_url: None,
        control_endpoint: None,
        ticket_signing_secret_ref: MediaRelaySecretRef {
            name: "suyori-prod-media-relay".to_owned(),
            ticket_signing_key: "ticket-signing-key".to_owned(),
            control_auth_token_key: Some("control-token".to_owned()),
        },
        ticket_ttl_seconds: Some(900),
        revocation: Some(MediaRelayRevocationSpec {
            heartbeat_seconds: Some(15),
            staleness_window_seconds: Some(60),
            replay_buffer_size: Some(4096),
            fail_closed: Some(true),
        }),
        max_concurrent_streams: Some(64),
        autoscaling: Some(MediaRelayAutoscalingSpec {
            min_replicas: 2,
            max_replicas: 6,
            target_cpu_utilization_percentage: Some(70),
            target_memory_utilization_percentage: Some(80),
        }),
    }
}

#[test]
fn compiles_media_relay_resources_and_v1_1_config_fields() {
    let mut instance = sample_ha_instance();
    instance.spec.media_relay = Some(sample_media_relay());
    let policy = instance
        .spec
        .delivery_policies
        .get_mut("direct_first")
        .expect("delivery policy");
    policy.max_failover_attempts = Some(4);
    policy.resolution_deadline_ms = Some(12_000);
    instance
        .spec
        .metadata
        .as_mut()
        .expect("metadata")
        .domain_precedence
        .as_mut()
        .expect("domain_precedence")
        .anime
        .as_mut()
        .expect("anime")
        .numbering = vec!["metadata_anilist".to_owned()];

    let compiled = compile_instance(&instance, &sample_plugins(), &[], &[], &[])
        .expect("media-relay compilation must succeed");
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("config.yaml with media_relay must satisfy v1.1.0 config.schema.json");

    let cfg: Value = serde_norway::from_str(&compiled.config_yaml).expect("valid YAML");
    assert_eq!(
        cfg.pointer("/media_relay/public_base_url"),
        Some(&json!("https://media.example.org/media"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/internal_base_url"),
        Some(&json!("http://suyori-prod-media-relay:8082/media"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/control_listen"),
        Some(&json!("0.0.0.0:9091"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/control_endpoint"),
        Some(&json!("http://suyori-prod-relay-control:9091"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/control_auth_token_file"),
        Some(&json!("file:///run/secrets/media-relay/control-token"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/ticket_signing_key_file"),
        Some(&json!("file:///run/secrets/media-relay/ticket-signing-key"))
    );
    assert_eq!(
        cfg.pointer("/media_relay/revocation/fail_closed"),
        Some(&json!(true))
    );
    assert_eq!(
        cfg.pointer("/delivery_policies/direct_first/max_failover_attempts"),
        Some(&json!(4))
    );
    assert_eq!(
        cfg.pointer("/delivery_policies/direct_first/resolution_deadline_ms"),
        Some(&json!(12_000))
    );
    assert_eq!(
        cfg.pointer("/metadata/domain_precedence/anime/numbering"),
        Some(&json!(["metadata_anilist"]))
    );

    // Core Deployment exposes relay-control port and mounts shared secret read-only.
    let core_pod = compiled.deployment.spec.template.spec.as_ref().unwrap();
    let core_container = &core_pod.containers[0];
    assert!(
        core_container
            .ports
            .as_ref()
            .unwrap()
            .iter()
            .any(|p| p.name.as_deref() == Some("relay-control") && p.container_port == 9091)
    );
    assert!(
        core_container
            .volume_mounts
            .as_ref()
            .unwrap()
            .iter()
            .any(|m| m.mount_path == MEDIA_RELAY_SECRET_MOUNT_PATH && m.read_only == Some(true))
    );

    // Core NetworkPolicy isolates relay-control to this instance's media-relay pods.
    let ingress = compiled
        .network_policy
        .spec
        .as_ref()
        .unwrap()
        .ingress
        .as_ref()
        .unwrap();
    let control_rule = ingress
        .iter()
        .find(|r| {
            r.ports.as_ref().is_some_and(|ports| {
                ports
                    .iter()
                    .any(|p| p.port == Some(IntOrString::String("relay-control".into())))
            })
        })
        .expect("relay-control ingress rule");
    let peer_labels = control_rule
        .from
        .as_ref()
        .unwrap()
        .first()
        .unwrap()
        .pod_selector
        .as_ref()
        .unwrap()
        .match_labels
        .as_ref()
        .unwrap();
    assert_eq!(peer_labels["app.kubernetes.io/component"], "media-relay");
    assert_eq!(peer_labels["app.kubernetes.io/instance"], "prod");

    // Managed media-relay resources are hardened, secret-projected, and HPA-owned.
    let relay = compiled.media_relay.expect("media-relay resources");
    assert_eq!(
        relay.control_service.metadata.name.as_deref(),
        Some("suyori-prod-relay-control")
    );
    assert_eq!(
        relay.service.metadata.name.as_deref(),
        Some("suyori-prod-media-relay")
    );
    assert_eq!(
        relay.deployment.metadata.name.as_deref(),
        Some("suyori-prod-media-relay")
    );
    assert!(
        relay.deployment.spec.replicas.is_none(),
        "Deployment replicas must be omitted when HPA manages scaling"
    );
    let pod_spec = relay.deployment.spec.template.spec.as_ref().unwrap();
    assert_eq!(pod_spec.automount_service_account_token, Some(false));
    let container = &pod_spec.containers[0];
    let sec = container.security_context.as_ref().unwrap();
    assert_eq!(sec.run_as_non_root, Some(true));
    assert_eq!(sec.read_only_root_filesystem, Some(true));
    assert_eq!(sec.allow_privilege_escalation, Some(false));
    assert_eq!(sec.run_as_user, Some(DISTROLESS_NONROOT_UID));
    let env_map: BTreeMap<&str, &str> = container
        .env
        .as_ref()
        .unwrap()
        .iter()
        .map(|e| (e.name.as_str(), e.value.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        env_map["SUYORI_MEDIA_RELAY_CONTROL_ENDPOINT"],
        "http://suyori-prod-relay-control:9091"
    );
    assert_eq!(
        env_map["SUYORI_MEDIA_RELAY_TICKET_SIGNING_KEY_FILE"],
        "file:///run/secrets/media-relay/ticket-signing-key"
    );
    assert_eq!(
        env_map["SUYORI_MEDIA_RELAY_CONTROL_AUTH_TOKEN_FILE"],
        "file:///run/secrets/media-relay/control-token"
    );
    assert_eq!(env_map["SUYORI_MEDIA_RELAY_MAX_CONCURRENT_STREAMS"], "64");
    assert_eq!(
        env_map["SUYORI_MEDIA_RELAY_REVOCATION_STALENESS_SECS"],
        "60"
    );
    assert_eq!(env_map["SUYORI_MEDIA_RELAY_REVOCATION_FAIL_CLOSED"], "true");

    let secret_vol = pod_spec.volumes.as_ref().unwrap()[0]
        .secret
        .as_ref()
        .unwrap();
    assert_eq!(secret_vol.default_mode, Some(0o440));
    assert_eq!(secret_vol.optional, Some(false));
    let keys: Vec<&str> = secret_vol
        .items
        .as_ref()
        .unwrap()
        .iter()
        .map(|i| i.key.as_str())
        .collect();
    assert_eq!(keys, vec!["control-token", "ticket-signing-key"]);

    let hpa = relay.hpa.expect("HPA should be emitted");
    assert_eq!(
        hpa.metadata.name.as_deref(),
        Some("suyori-prod-media-relay")
    );
    let hpa_spec = hpa.spec;
    assert_eq!(hpa_spec.min_replicas, Some(2));
    assert_eq!(hpa_spec.max_replicas, 6);
    assert_eq!(hpa_spec.metrics.as_ref().unwrap().len(), 2);
}

#[test]
fn omits_hpa_and_sets_replicas_when_autoscaling_is_disabled() {
    let mut instance = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.autoscaling = None;
    relay.replicas = 3;
    relay.ticket_signing_secret_ref.control_auth_token_key = None;
    instance.spec.media_relay = Some(relay);

    let compiled = compile_instance(&instance, &[], &[], &[], &[]).expect("compile succeeds");
    let relay_res = compiled.media_relay.expect("media-relay resources");
    assert!(relay_res.hpa.is_none());
    assert_eq!(relay_res.deployment.spec.replicas, Some(3));
}

#[test]
fn rejects_invalid_media_relay_ports_secrets_and_autoscaling() {
    let mut empty_image = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.image = "  ".to_owned();
    empty_image.spec.media_relay = Some(relay);

    let mut colliding_control_port = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.control_port = 8080;
    colliding_control_port.spec.media_relay = Some(relay);

    let mut reserved_secret = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.ticket_signing_secret_ref.name = reserved_secret.spec.security_secret_ref.name.clone();
    reserved_secret.spec.media_relay = Some(relay);

    let mut dup_keys = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.ticket_signing_secret_ref.control_auth_token_key =
        Some(relay.ticket_signing_secret_ref.ticket_signing_key.clone());
    dup_keys.spec.media_relay = Some(relay);

    let mut bad_hpa = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.autoscaling = Some(MediaRelayAutoscalingSpec {
        min_replicas: 4,
        max_replicas: 2,
        target_cpu_utilization_percentage: Some(70),
        target_memory_utilization_percentage: None,
    });
    bad_hpa.spec.media_relay = Some(relay);

    let mut plugin_collision = sample_ha_instance();
    plugin_collision.spec.media_relay = Some(sample_media_relay());
    let mut plugins = sample_plugins();
    plugins[0].spec.secret_files.insert(
        "sneaky".to_owned(),
        "file:///run/secrets/media-relay/ticket-signing-key".to_owned(),
    );
    assert!(compile_instance(&plugin_collision, &plugins, &[], &[], &[]).is_err());

    let mut bad_url = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.public_base_url = "ftp://media.example.org/media".to_owned();
    bad_url.spec.media_relay = Some(relay);

    let mut bad_ttl = sample_ha_instance();
    let mut relay = sample_media_relay();
    relay.ticket_ttl_seconds = Some(2);
    bad_ttl.spec.media_relay = Some(relay);

    for invalid in [
        empty_image,
        colliding_control_port,
        reserved_secret,
        dup_keys,
        bad_hpa,
    ] {
        assert!(
            matches!(
                compile_instance(&invalid, &[], &[], &[], &[]),
                Err(OperatorError::InvalidInstance(_))
            ),
            "expected InvalidInstance rejection"
        );
    }
    for invalid in [bad_url, bad_ttl] {
        assert!(
            matches!(
                compile_instance(&invalid, &[], &[], &[], &[]),
                Err(OperatorError::SchemaValidationFailed { .. })
            ),
            "expected SchemaValidationFailed rejection"
        );
    }
}

#[test]
fn crd_schema_covers_v1_1_media_relay_and_precedence_fields() {
    let contract: Value =
        serde_json::from_str(SchemaKind::ServerConfig.raw_schema()).expect("contract schema");
    let crd = all_crds()
        .into_iter()
        .find(|item| item.spec.names.kind == "SuyoriInstance")
        .expect("SuyoriInstance CRD");
    let crd_val = serde_json::to_value(crd).expect("serializable CRD");
    let spec_props = &crd_val["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"]
        ["properties"];

    assert!(spec_props.get("media_relay").is_some());
    assert!(
        spec_props["media_relay"]["properties"]["revocation"]["properties"]
            .get("fail_closed")
            .is_some()
    );
    assert!(
        spec_props["media_relay"]["properties"]["autoscaling"]["properties"]
            .get("max_replicas")
            .is_some()
    );

    let keys = |obj: &Value| {
        let mut out: Vec<String> = obj.as_object().expect("object").keys().cloned().collect();
        out.sort();
        out
    };
    assert_eq!(
        keys(&contract["$defs"]["metadataPrecedence"]["properties"]),
        keys(
            &spec_props["metadata"]["properties"]["domain_precedence"]["properties"]["anime"]["properties"]
        )
    );
}
