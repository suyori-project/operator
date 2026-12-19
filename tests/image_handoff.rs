//! Image selection must agree across Kubernetes defaulting, Serde and the Deployment.

use serde_json::{Value, json};
use suyori_operator::crds::{DEFAULT_CORE_IMAGE, all_crds};
use suyori_operator::{SchemaKind, SuyoriInstance, compile_instance, validate_json_value};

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
    let resources = compile_instance(&instance, &[], &[], &[]).expect("valid deployment");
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
    let resources = compile_instance(&instance, &[], &[], &[]).expect("valid deployment");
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
