//! Ranking profiles must survive Kubernetes admission and compilation to ServerConfig.

use super::*;
use suyori_operator::crds::PluginCategory;
use suyori_operator::{OperatorError, SuyoriPlugin};

fn with_profile(profile: Value) -> SuyoriInstance {
    let mut input = resource();
    input["spec"]["ranking_profiles"] = json!({"living_room": profile});
    serde_json::from_value(input).expect("typed ranking profile")
}

fn indexer(enabled: bool) -> SuyoriPlugin {
    serde_json::from_value(json!({
        "apiVersion": "suyori.io/v1alpha1",
        "kind": "SuyoriPlugin",
        "metadata": {"name": "search-provider", "namespace": "suyori"},
        "spec": {
            "instance_ref": "example",
            "plugin_id": "search",
            "endpoint": "https://search.example.test",
            "categories": ["catalog", "indexer"],
            "enabled": enabled,
            "timeout_ms": 1200
        }
    }))
    .expect("typed indexer")
}

fn compiled(profile: Value, enabled: bool) -> Value {
    let instance = with_profile(profile.clone());
    let resources =
        compile_instance(&instance, &[indexer(enabled)], &[], &[], &[]).expect("valid ranking");
    let data = resources.config_map.data.expect("compiled ConfigMap");
    let server: Value = serde_norway::from_str(&data["config.yaml"]).expect("server YAML");
    assert_eq!(server["ranking_profiles"]["living_room"], profile);
    assert_eq!(server["plugins"][0]["enabled"], enabled);
    assert_eq!(server["plugins"][0]["timeout_ms"], 1200);
    server
}

#[test]
fn every_ranking_field_survives_crd_and_config_map_projection() {
    let profile = json!({
        "cached_only": false,
        "max_size_bytes": 21_474_836_480_u64,
        "exclude_tags": ["cam", "dv_only"],
        "preferred_audio_languages": ["ja", "en-US"],
        "preferred_subtitle_languages": ["tr", "en"],
        "preferred_groups": ["Studio Two", "Collective"],
        "blocked_groups": ["Studio Two"],
        "min_episode_size_bytes": 1,
        "max_episode_size_bytes": 8_589_934_592_u64,
        "min_bitrate_kbps": 100,
        "max_bitrate_kbps": 20000,
        "discovery_cache_ttl_seconds": 0,
        "indexer_budgets": {"search": {"timeout_ms": 1800}},
        "allowed_protocols": ["http_direct", "storage_path"],
        "rule_packs": ["tv_safe_hdr"],
        "signal_weights": {"tv_dv_only": -40}
    });
    let contract: Value =
        serde_json::from_str(SchemaKind::ServerConfig.raw_schema()).expect("schema");
    let fields = &contract["properties"]["ranking_profiles"]["additionalProperties"]["properties"];
    let crd = all_crds()
        .into_iter()
        .find(|item| item.spec.names.kind == "SuyoriInstance")
        .expect("instance CRD");
    let crd = serde_json::to_value(crd).expect("serialized CRD");
    let spec = &crd["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"]["spec"];
    let declared = &spec["properties"]["ranking_profiles"]["additionalProperties"];
    let keys = |obj: &Value| {
        obj.as_object()
            .expect("fields")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(fields), keys(&declared["properties"]));
    assert_eq!(keys(fields), keys(&profile));
    let budgets = &declared["properties"]["indexer_budgets"]["additionalProperties"];
    assert_eq!(budgets["required"], json!(["timeout_ms"]));
    assert_eq!(budgets["properties"]["timeout_ms"]["minimum"], 100.0);
    assert_eq!(budgets["properties"]["timeout_ms"]["maximum"], 120000.0);
    for enabled in [true, false] {
        compiled(profile.clone(), enabled);
    }
}

#[test]
fn optional_limits_preserve_omission_equal_bounds_and_inclusive_endpoints() {
    let original = compiled(json!({"cached_only": true}), true);
    assert!(
        original["ranking_profiles"]["living_room"]
            .get("discovery_cache_ttl_seconds")
            .is_none()
    );
    for timeout in [100, 120000] {
        compiled(
            json!({
                "discovery_cache_ttl_seconds": 3600,
                "indexer_budgets": {"search": {"timeout_ms": timeout}},
                "min_episode_size_bytes": 1,
                "max_episode_size_bytes": 1,
                "min_bitrate_kbps": u32::MAX,
                "max_bitrate_kbps": u32::MAX
            }),
            false,
        );
    }
    compiled(
        json!({"min_episode_size_bytes": u64::MAX, "max_bitrate_kbps": 1}),
        true,
    );
}

#[test]
fn budgets_only_reference_configured_indexers_for_this_instance() {
    let instance = with_profile(json!({"indexer_budgets": {"search": {"timeout_ms": 500}}}));
    let mut other_namespace = indexer(true);
    other_namespace.metadata.namespace = Some("unrelated".into());
    let mut other_instance = indexer(true);
    other_instance.spec.instance_ref = "other".into();
    let mut non_indexer = indexer(false);
    non_indexer.spec.categories = vec![PluginCategory::Catalog];
    for plugins in [
        vec![],
        vec![non_indexer],
        vec![other_instance],
        vec![other_namespace],
    ] {
        let err =
            compile_instance(&instance, &plugins, &[], &[], &[]).expect_err("missing indexer");
        assert!(
            matches!(err, OperatorError::InvalidInstance(ref message) if message.contains("indexer_budgets"))
        );
    }
}

#[test]
fn rejects_inverted_episode_and_bitrate_bounds() {
    for key in ["episode_size_bytes", "bitrate_kbps"] {
        let profile = json!({format!("min_{key}"): 11, format!("max_{key}"): 10});
        let err = compile_instance(&with_profile(profile), &[], &[], &[], &[])
            .expect_err("inverted bounds");
        assert!(
            matches!(err, OperatorError::InvalidInstance(ref message) if message.contains(key))
        );
    }
}

#[test]
fn schema_rejects_invalid_ranking_values_before_applying_a_workload() {
    for profile in [
        json!({"exclude_tags": ["Not Normalized"]}),
        json!({"preferred_audio_languages": ["ja", "ja"]}),
        json!({"preferred_subtitle_languages": ["en_US"]}),
        json!({"preferred_groups": [" padded"]}),
        json!({"blocked_groups": ["A".repeat(129)]}),
        json!({"min_episode_size_bytes": 0}),
        json!({"max_bitrate_kbps": 0}),
        json!({"discovery_cache_ttl_seconds": 3601}),
        json!({"indexer_budgets": {"search": {"timeout_ms": 99}}}),
        json!({"indexer_budgets": {"search": {"timeout_ms": 120001}}}),
    ] {
        let err = compile_instance(&with_profile(profile), &[indexer(true)], &[], &[], &[])
            .expect_err("invalid ranking value");
        assert!(matches!(err, OperatorError::SchemaValidationFailed { .. }));
    }
}

#[test]
fn diagnostics_report_the_schema_rule_without_rejected_keys_or_values() {
    let mut input = resource();
    input["spec"]["ranking_profiles"] = json!({
        "sample_profile_marker": {
            "preferred_groups": ["sample_group_marker", "sample_group_marker"]
        }
    });
    let instance = serde_json::from_value(input).expect("typed instance");
    let error = compile_instance(&instance, &[], &[], &[], &[]).expect_err("duplicate preference");
    for diagnostic in [error.to_string(), format!("{error:?}")] {
        assert!(!diagnostic.contains("sample_group_marker"));
        assert!(!diagnostic.contains("sample_profile_marker"));
        assert!(diagnostic.contains("config.yaml"));
        assert!(diagnostic.contains("uniqueItems"));
    }
}
