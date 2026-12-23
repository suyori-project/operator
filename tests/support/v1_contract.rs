//! Suyori contracts v1.0.0 parity tests: ServerConfig fields, CRD schema coverage,
//! and SuyoriCatalog compilation.
use super::*;

#[test]
fn compiles_all_v1_server_identity_delivery_override_variant_and_prewarm_fields() {
    let mut instance = sample_ha_instance();
    instance.spec.ops_auth_required = Some(true);
    instance.spec.cors_allowed_origins = vec![
        "https://app.example.org".to_owned(),
        "https://tv.example.org".to_owned(),
    ];
    instance.spec.cookie_secure = Some(false);
    instance.spec.prewarm_threshold_percent = Some(90);

    let identity = instance.spec.identity.as_mut().expect("identity");
    identity.provisioning_mode = Some(ProvisioningMode::ScimOnly);
    identity.session_ttl_seconds = Some(86_400);

    instance
        .spec
        .delivery_policies
        .get_mut("direct_first")
        .expect("delivery policy")
        .max_video_bitrate_kbps = Some(20_000);

    instance.spec.profile_policy_overrides.insert(
        "019b2e80-7f00-7000-8000-000000000001".to_owned(),
        PolicyBindingSpec {
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: Some("direct_first".to_owned()),
        },
    );

    instance.spec.client_variants = vec![
        ClientVariantSpec {
            id: "smart_tv".to_owned(),
            conditions: ClientVariantMatchSpec {
                platform: None,
                player_engine: None,
                user_agent_contains: Some("SmartTV".to_owned()),
            },
            ranking_profile: None,
            delivery_policy: Some("direct_first".to_owned()),
        },
        ClientVariantSpec {
            id: "browser_safe".to_owned(),
            conditions: ClientVariantMatchSpec {
                platform: Some("web".to_owned()),
                player_engine: Some("html5".to_owned()),
                user_agent_contains: None,
            },
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: Some("direct_first".to_owned()),
        },
    ];

    let compiled = compile_instance(&instance, &sample_plugins(), &[], &[], &[])
        .expect("v1.0.0 fields should compile cleanly");
    validate_yaml_document(SchemaKind::ServerConfig, &compiled.config_yaml)
        .expect("compiled config must pass v1.0.0 config.schema.json");

    let doc: Value = serde_norway::from_str(&compiled.config_yaml).expect("valid YAML");
    assert_eq!(doc.pointer("/server/ops_auth_required"), Some(&json!(true)));
    assert_eq!(
        doc.pointer("/server/cors_allowed_origins"),
        Some(&json!([
            "https://app.example.org",
            "https://tv.example.org"
        ]))
    );
    assert_eq!(doc.pointer("/server/cookie_secure"), Some(&json!(false)));
    assert_eq!(
        doc.pointer("/identity/provisioning_mode"),
        Some(&json!("scim_only"))
    );
    assert_eq!(
        doc.pointer("/identity/session_ttl_seconds"),
        Some(&json!(86_400))
    );
    assert_eq!(
        doc.pointer("/delivery_policies/direct_first/max_video_bitrate_kbps"),
        Some(&json!(20_000))
    );
    assert_eq!(
        doc.pointer("/profile_policy_overrides/019b2e80-7f00-7000-8000-000000000001"),
        Some(&json!({
            "ranking_profile": "default_direct",
            "delivery_policy": "direct_first"
        }))
    );
    assert_eq!(
        doc.pointer("/client_variants"),
        Some(&json!([
            {
                "id": "smart_tv",
                "match": {"user_agent_contains": "SmartTV"},
                "delivery_policy": "direct_first"
            },
            {
                "id": "browser_safe",
                "match": {"platform": "web", "player_engine": "html5"},
                "ranking_profile": "default_direct",
                "delivery_policy": "direct_first"
            }
        ]))
    );
    assert_eq!(doc.pointer("/prewarm_threshold_percent"), Some(&json!(90)));
}

#[test]
fn crd_schemas_cover_every_v1_delivery_identity_and_prewarm_field() {
    let contract: Value =
        serde_json::from_str(SchemaKind::ServerConfig.raw_schema()).expect("contract schema");
    let crd = all_crds()
        .into_iter()
        .find(|item| item.spec.names.kind == "SuyoriInstance")
        .expect("SuyoriInstance CRD");
    let crd_val = serde_json::to_value(crd).expect("serializable CRD");
    let spec_props = &crd_val["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"]
        ["properties"];

    let keys = |obj: &Value| {
        let mut out: Vec<String> = obj.as_object().expect("object").keys().cloned().collect();
        out.sort();
        out
    };
    assert_eq!(
        keys(&contract["properties"]["delivery_policies"]["additionalProperties"]["properties"]),
        keys(&spec_props["delivery_policies"]["additionalProperties"]["properties"])
    );
    assert_eq!(
        keys(&contract["properties"]["identity"]["properties"]),
        keys(&spec_props["identity"]["properties"])
    );
    assert_eq!(
        spec_props["prewarm_threshold_percent"]["minimum"],
        json!(1.0)
    );
    assert_eq!(
        spec_props["prewarm_threshold_percent"]["maximum"],
        json!(100.0)
    );
    assert_eq!(
        spec_props["identity"]["properties"]["provisioning_mode"]["enum"],
        json!(["jit", "scim_only"])
    );
    assert_eq!(
        spec_props["identity"]["properties"]["session_ttl_seconds"]["minimum"],
        json!(300.0)
    );
    assert_eq!(
        spec_props["identity"]["properties"]["session_ttl_seconds"]["maximum"],
        json!(2_592_000.0)
    );
    for field in [
        "ops_auth_required",
        "cors_allowed_origins",
        "cookie_secure",
        "profile_policy_overrides",
        "client_variants",
        "prewarm_threshold_percent",
    ] {
        assert!(
            spec_props.get(field).is_some(),
            "SuyoriInstance CRD missing {field}"
        );
    }
}

#[test]
fn suyori_catalog_round_trips_filters_scope_and_validates_bundle_schema() {
    let instance = sample_ha_instance();

    // Unrelated namespace or terminating catalog must be ignored.
    let mut ignored = sample_catalogs();
    ignored[0].metadata.namespace = Some("other".to_owned());
    let without_catalogs = compile_instance(&instance, &[], &ignored, &[], &[])
        .expect("ignored catalogs should not emit catalogs.yaml");
    assert!(without_catalogs.catalogs_yaml.is_none());
    assert!(
        !without_catalogs
            .config_map
            .data
            .as_ref()
            .unwrap()
            .contains_key("catalogs.yaml")
    );
    assert!(!without_catalogs.config_yaml.contains("catalog_files"));

    // Empty catalogs list fails CatalogBundle minItems: 1.
    let mut empty = sample_catalogs();
    empty[0].spec.catalogs.clear();
    let err = compile_instance(&instance, &[], &empty, &[], &[])
        .expect_err("empty catalogs must fail CatalogBundle schema");
    assert!(matches!(
        err,
        OperatorError::SchemaValidationFailed {
            document: "catalogs.yaml",
            ..
        }
    ));

    // Invalid cache_ttl_seconds (< 30) fails CatalogBundle schema.
    let mut low_ttl = sample_catalogs();
    low_ttl[0].spec.catalogs[0].cache_ttl_seconds = Some(15);
    let err = compile_instance(&instance, &[], &low_ttl, &[], &[])
        .expect_err("cache_ttl_seconds < 30 must fail CatalogBundle schema");
    assert!(matches!(
        err,
        OperatorError::SchemaValidationFailed {
            document: "catalogs.yaml",
            ..
        }
    ));

    // Deserializing all three source kinds from Kubernetes JSON matches CatalogBundle schema.
    let catalog_crd: SuyoriCatalog = serde_json::from_value(json!({
        "apiVersion": "suyori.io/v1alpha1",
        "kind": "SuyoriCatalog",
        "metadata": {"name": "feeds", "namespace": "suyori"},
        "spec": {
            "instance_ref": "prod",
            "catalogs": [
                {
                    "id": "anime_trending",
                    "title": "Trending Anime",
                    "domain": "anime",
                    "cache_ttl_seconds": 1800,
                    "stale_while_revalidate_seconds": 86400,
                    "source": {
                        "type": "plugin_catalog",
                        "plugin_id": "metadata_anilist",
                        "remote_catalog_id": "trending",
                        "filters": {"is_adult": "false"}
                    }
                },
                {
                    "id": "anime_recs",
                    "title": "Recommended",
                    "domain": "anime",
                    "source": {
                        "type": "plugin_recommendation",
                        "plugin_id": "metadata_anilist",
                        "seed_statuses": ["watching", "completed"],
                        "min_seed_score": 80
                    }
                },
                {
                    "id": "local_movies",
                    "title": "Local Movies",
                    "domain": "movie",
                    "source": {
                        "type": "local_canonical"
                    }
                }
            ]
        }
    }))
    .expect("SuyoriCatalog JSON must deserialize");

    let compiled = compile_instance(&instance, &[], &[catalog_crd], &[], &[])
        .expect("SuyoriCatalog compilation must succeed");
    let catalogs_yaml = compiled.catalogs_yaml.as_deref().expect("catalogs.yaml");
    validate_yaml_document(SchemaKind::CatalogBundle, catalogs_yaml)
        .expect("catalogs.yaml must pass CatalogBundle schema");
    let bundle: Value = serde_norway::from_str(catalogs_yaml).expect("valid YAML");
    assert_eq!(bundle["apiVersion"], "suyori.io/v1");
    assert_eq!(bundle["kind"], "CatalogBundle");
    assert_eq!(bundle["catalogs"].as_array().unwrap().len(), 3);
    assert_eq!(
        bundle["catalogs"][2]["source"],
        json!({"type": "local_canonical"})
    );
}
