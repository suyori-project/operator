//! The operator must preserve API defaults and schema values in rendered resources.

use serde_json::{Value, json};
use suyori_operator::crds::{DEFAULT_CORE_IMAGE, all_crds};
use suyori_operator::{
    SchemaKind, SuyoriInstance, SuyoriSmartView, compile_instance, validate_json_value,
};

#[path = "support/ranking.rs"]
mod ranking;

fn resource() -> Value {
    json!({
        "apiVersion": "suyori.io/v1alpha1",
        "kind": "SuyoriInstance",
        "metadata": { "name": "example", "namespace": "suyori" },
        "spec": {
            "ha_mode": true,
            "replicas": 2,
            "postgres_secret_ref": {"name": "database", "tls_mode": "verify-full"},
            "security_secret_ref": {"name": "security"},
            "infrastructure": {
                "event_bus": {"backend": "postgres"},
                "client_transport": {"backend": "websocket_and_sse"},
                "distributed_cache": {"backend": "postgres"},
                "presence_store": {"backend": "postgres"},
                "outbox_queue": {"backend": "postgres"},
                "lease_coordinator": {"backend": "postgres"}
            }
        }
    })
}

fn assert_handoff(input: Value, expected: &str) {
    let instance: SuyoriInstance = serde_json::from_value(input).expect("valid instance");
    assert_eq!(instance.spec.image, expected);
    let resources = compile_instance(&instance, &[], &[], &[], &[]).expect("valid deployment");
    let pod = resources.deployment.spec.template.spec.expect("pod spec");
    let core = pod
        .containers
        .iter()
        .find(|c| c.name == "core")
        .expect("Core container");
    assert_eq!(core.image.as_deref(), Some(expected));
}

#[test]
fn omitted_image_matches_crd_and_immutable_core_default() {
    let digest = DEFAULT_CORE_IMAGE
        .strip_prefix("ghcr.io/suyori-project/core@sha256:")
        .expect("Core must use an immutable GHCR digest");
    assert_eq!(digest.len(), 64);
    assert!(
        digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let crd = all_crds()
        .into_iter()
        .find(|crd| crd.spec.names.kind == "SuyoriInstance")
        .expect("instance CRD");
    let schema = serde_json::to_value(crd).expect("serializable schema");
    let image = schema.pointer(
        "/spec/versions/0/schema/openAPIV3Schema/properties/spec/properties/image/default",
    );
    assert_eq!(image.and_then(Value::as_str), Some(DEFAULT_CORE_IMAGE));
    assert_handoff(resource(), DEFAULT_CORE_IMAGE);
}

#[test]
fn supplied_image_is_preserved() {
    let custom = "registry.example.org/testing/core:custom";
    let mut input = resource();
    input["spec"]["image"] = json!(custom);
    assert_handoff(input, custom);
}

#[test]
fn embedded_schema_checks_optional_prewarm_threshold() {
    let instance: SuyoriInstance = serde_json::from_value(resource()).expect("valid instance");
    let resources = compile_instance(&instance, &[], &[], &[], &[]).expect("valid deployment");
    let mut server: Value = serde_norway::from_str(&resources.config_yaml).expect("server YAML");
    for (percent, valid) in [(0, false), (1, true), (85, true), (100, true), (101, false)] {
        server["prewarm_threshold_percent"] = json!(percent);
        assert_eq!(
            validate_json_value(SchemaKind::ServerConfig, &server).is_ok(),
            valid,
            "threshold {percent}"
        );
    }
}

#[test]
fn smart_view_builtins_match_the_contract_and_round_trip_through_the_config_map() {
    let schema: Value = serde_json::from_str(SchemaKind::SmartViewBundle.raw_schema())
        .expect("embedded SmartView schema");
    let names = schema["properties"]["views"]["items"]["properties"]["builtin"]["enum"]
        .as_array()
        .expect("contract builtins");
    let crd = all_crds()
        .into_iter()
        .find(|crd| crd.spec.names.kind == "SuyoriSmartView")
        .expect("SmartView CRD");
    let crd = serde_json::to_value(crd).expect("serializable CRD");
    let properties = &crd["spec"]["versions"][0]["schema"]["openAPIV3Schema"]["properties"];
    let declared = &properties["spec"]["properties"]["views"]["items"]["properties"]["builtin"];
    let builtins = declared["enum"].as_array().expect("CRD builtins");
    assert_eq!(builtins.len(), names.len());
    for preset in ["missed_sequels", "sequels_missed", "sequels_you_missed"] {
        assert!(names.contains(&json!(preset)));
    }

    let instance: SuyoriInstance = serde_json::from_value(resource()).expect("valid instance");
    for name in names {
        assert!(builtins.contains(name), "CRD is missing builtin {name}");
        let definition = json!({
            "id": "watch_list", "title": "Watch list", "domain": "mixed",
            "uses": ["home"], "builtin": name
        });
        let view: SuyoriSmartView = serde_json::from_value(json!({
            "apiVersion": "suyori.io/v1alpha1",
            "kind": "SuyoriSmartView",
            "metadata": {"name": "home", "namespace": "suyori"},
            "spec": {"instance_ref": "example", "views": [definition]}
        }))
        .expect("CRD must accept every contract builtin");
        let resources = compile_instance(&instance, &[], &[], &[view], &[]).expect("valid view");
        let data = resources.config_map.data.expect("ConfigMap data");
        let bundle: Value =
            serde_norway::from_str(&data["smart-views.yaml"]).expect("SmartView bundle");
        assert_eq!(bundle["views"][0], definition);
    }
}
