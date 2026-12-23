//! Policy reference validation and tightened v1.0.0 ServerConfig schema rejections.
use super::*;

#[test]
fn rejects_unknown_policy_references_and_duplicate_variant_ids_without_leaking_input() {
    let secret_marker = "secret_policy_marker";
    let uuid_key = "019b2e80-7f00-7000-8000-000000000001";

    let mut bad_rbac_rank = sample_ha_instance();
    bad_rbac_rank
        .spec
        .identity
        .as_mut()
        .unwrap()
        .rbac
        .as_mut()
        .unwrap()
        .roles
        .get_mut("operator")
        .unwrap()
        .ranking_profile = Some(secret_marker.to_owned());

    let mut bad_rbac_delivery = sample_ha_instance();
    bad_rbac_delivery
        .spec
        .identity
        .as_mut()
        .unwrap()
        .rbac
        .as_mut()
        .unwrap()
        .roles
        .get_mut("member")
        .unwrap()
        .delivery_policy = Some(secret_marker.to_owned());

    let mut bad_override_rank = sample_ha_instance();
    bad_override_rank.spec.profile_policy_overrides.insert(
        uuid_key.to_owned(),
        PolicyBindingSpec {
            ranking_profile: Some(secret_marker.to_owned()),
            delivery_policy: None,
        },
    );

    let mut bad_override_delivery = sample_ha_instance();
    bad_override_delivery.spec.profile_policy_overrides.insert(
        uuid_key.to_owned(),
        PolicyBindingSpec {
            ranking_profile: None,
            delivery_policy: Some(secret_marker.to_owned()),
        },
    );

    let mut bad_variant_rank = sample_ha_instance();
    bad_variant_rank.spec.client_variants = vec![ClientVariantSpec {
        id: "tv_variant".to_owned(),
        conditions: ClientVariantMatchSpec {
            platform: Some("tv".to_owned()),
            ..Default::default()
        },
        ranking_profile: Some(secret_marker.to_owned()),
        delivery_policy: None,
    }];

    let mut bad_variant_delivery = sample_ha_instance();
    bad_variant_delivery.spec.client_variants = vec![ClientVariantSpec {
        id: "web_variant".to_owned(),
        conditions: ClientVariantMatchSpec {
            platform: Some("web".to_owned()),
            ..Default::default()
        },
        ranking_profile: None,
        delivery_policy: Some(secret_marker.to_owned()),
    }];

    let mut dup_variants = sample_ha_instance();
    dup_variants.spec.client_variants = vec![
        ClientVariantSpec {
            id: secret_marker.to_owned(),
            conditions: ClientVariantMatchSpec {
                platform: Some("web".to_owned()),
                ..Default::default()
            },
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: None,
        },
        ClientVariantSpec {
            id: secret_marker.to_owned(),
            conditions: ClientVariantMatchSpec {
                platform: Some("android".to_owned()),
                ..Default::default()
            },
            ranking_profile: None,
            delivery_policy: Some("direct_first".to_owned()),
        },
    ];

    let cases = [
        (
            bad_rbac_rank,
            "unknown ranking_profile reference in identity.rbac.roles",
        ),
        (
            bad_rbac_delivery,
            "unknown delivery_policy reference in identity.rbac.roles",
        ),
        (
            bad_override_rank,
            "unknown ranking_profile reference in profile_policy_overrides",
        ),
        (
            bad_override_delivery,
            "unknown delivery_policy reference in profile_policy_overrides",
        ),
        (
            bad_variant_rank,
            "unknown ranking_profile reference in client_variants[0]",
        ),
        (
            bad_variant_delivery,
            "unknown delivery_policy reference in client_variants[0]",
        ),
        (dup_variants, "duplicate id at client_variants[1].id"),
    ];

    for (instance, expected_fragment) in cases {
        let err = compile_instance(&instance, &[], &[], &[], &[])
            .expect_err("invalid policy reference or duplicate variant must fail");
        assert!(
            matches!(err, OperatorError::InvalidInstance(ref msg) if msg == expected_fragment),
            "expected InvalidInstance({expected_fragment:?}), got {err:?}"
        );
        for diagnostic in [err.to_string(), format!("{err:?}")] {
            assert!(!diagnostic.contains(secret_marker));
            assert!(!diagnostic.contains(uuid_key));
        }
    }
}

#[test]
fn rejects_invalid_v1_schema_values_and_tightened_property_constraints() {
    let mut bad_prewarm_zero = sample_ha_instance();
    bad_prewarm_zero.spec.prewarm_threshold_percent = Some(0);

    let mut bad_prewarm_high = sample_ha_instance();
    bad_prewarm_high.spec.prewarm_threshold_percent = Some(101);

    let mut bad_cors_dup = sample_ha_instance();
    bad_cors_dup.spec.cors_allowed_origins = vec![
        "https://app.example.org".to_owned(),
        "https://app.example.org".to_owned(),
    ];

    let mut bad_cors_uri = sample_ha_instance();
    bad_cors_uri.spec.cors_allowed_origins = vec!["not a uri".to_owned()];

    let mut bad_session_ttl = sample_ha_instance();
    bad_session_ttl
        .spec
        .identity
        .as_mut()
        .unwrap()
        .session_ttl_seconds = Some(299);

    let mut bad_video_bitrate = sample_ha_instance();
    bad_video_bitrate
        .spec
        .delivery_policies
        .get_mut("direct_first")
        .unwrap()
        .max_video_bitrate_kbps = Some(0);

    let mut bad_override_uuid = sample_ha_instance();
    bad_override_uuid.spec.profile_policy_overrides.insert(
        "not-a-uuid".to_owned(),
        PolicyBindingSpec {
            ranking_profile: Some("default_direct".to_owned()),
            delivery_policy: None,
        },
    );

    let mut bad_override_empty = sample_ha_instance();
    bad_override_empty.spec.profile_policy_overrides.insert(
        "019b2e80-7f00-7000-8000-000000000001".to_owned(),
        PolicyBindingSpec::default(),
    );

    let mut bad_variant_empty_match = sample_ha_instance();
    bad_variant_empty_match.spec.client_variants = vec![ClientVariantSpec {
        id: "empty_match".to_owned(),
        conditions: ClientVariantMatchSpec::default(),
        ranking_profile: Some("default_direct".to_owned()),
        delivery_policy: None,
    }];

    let mut bad_variant_no_policy = sample_ha_instance();
    bad_variant_no_policy.spec.client_variants = vec![ClientVariantSpec {
        id: "no_policy".to_owned(),
        conditions: ClientVariantMatchSpec {
            platform: Some("web".to_owned()),
            ..Default::default()
        },
        ranking_profile: None,
        delivery_policy: None,
    }];

    let mut bad_status_fallback_key = sample_ha_instance();
    bad_status_fallback_key
        .spec
        .library_sync
        .as_mut()
        .unwrap()
        .trackers[0]
        .status_fallback_map
        .insert("on_hold".to_owned(), LibraryStatus::Paused);

    let mut bad_delivery_key = sample_ha_instance();
    bad_delivery_key
        .spec
        .delivery_policies
        .insert("INVALID_KEY".to_owned(), DeliveryPolicySpec::default());

    for invalid in [
        bad_prewarm_zero,
        bad_prewarm_high,
        bad_cors_dup,
        bad_cors_uri,
        bad_session_ttl,
        bad_video_bitrate,
        bad_override_uuid,
        bad_override_empty,
        bad_variant_empty_match,
        bad_variant_no_policy,
        bad_status_fallback_key,
        bad_delivery_key,
    ] {
        let err = compile_instance(&invalid, &[], &[], &[], &[])
            .expect_err("schema-invalid v1.0.0 field must be rejected");
        assert!(
            matches!(err, OperatorError::SchemaValidationFailed { .. }),
            "expected SchemaValidationFailed, got {err:?}"
        );
    }
}
