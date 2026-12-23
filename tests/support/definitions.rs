//! Structural CRD generation and installable manifest parity.
use super::*;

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
fn generates_all_five_crds_with_valid_structural_schemas() {
    let crds = all_crds();
    assert_eq!(crds.len(), 5);

    let yaml = render_crds_yaml().expect("CRD YAML generation should succeed");
    let docs: Vec<&str> = yaml
        .split("\n---\n")
        .filter(|doc| !doc.trim().is_empty())
        .collect();
    assert_eq!(docs.len(), 5, "expected 5 YAML documents separated by ---");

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
        assert!(
            !contains_key_recursively(schema, "const"),
            "CRD {crd_kind} openAPIV3Schema must not contain OpenAPI-invalid const"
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
            "SuyoriCatalog",
            "SuyoriSmartView",
            "SuyoriShelfLayout"
        ]
    );
}

#[test]
fn cli_crds_subcommand_prints_all_five_crds() {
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
    assert_eq!(stdout, include_str!("../../config/crd/suyori.io.yaml"));
    assert!(stdout.contains("kind: CustomResourceDefinition"));
    assert!(stdout.contains("kind: SuyoriInstance"));
    assert!(stdout.contains("kind: SuyoriPlugin"));
    assert!(stdout.contains("kind: SuyoriCatalog"));
    assert!(stdout.contains("kind: SuyoriSmartView"));
    assert!(stdout.contains("kind: SuyoriShelfLayout"));
}
