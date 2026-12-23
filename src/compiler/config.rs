//! Public ServerConfig projection and topology checks.

use super::media_relay::{default_relay_control_endpoint, default_relay_internal_base_url};
use super::{
    MEDIA_RELAY_SECRET_MOUNT_PATH, POSTGRES_SECRET_MOUNT_PATH, SECURITY_SECRET_MOUNT_PATH,
};
use crate::OperatorError;
use crate::crds::{
    CircuitBreakerSpec, ClientVariantSpec, DeliveryPolicySpec, IdentitySpec, InfraBackendKind,
    InfrastructureSpec, LibrarySyncSpec, MediaRelayRevocationSpec, MetadataSpec,
    OutboxQueueBackend, PluginCategory, PluginOpaqueConfig, PolicyBindingSpec, PostgresTlsMode,
    RankingProfileSpec, SuyoriInstance, SuyoriPlugin,
};
use crate::schema::{SchemaKind, validate_json_value, validate_yaml_document};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
struct CompiledServerConfig<'a> {
    #[serde(rename = "apiVersion")]
    api_version: &'static str,
    kind: &'static str,
    server: CompiledServerSection<'a>,
    database: CompiledDatabaseSection,
    security: CompiledSecuritySection,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_relay: Option<CompiledMediaRelaySection<'a>>,
    infrastructure: &'a InfrastructureSpec,
    plugins: Vec<CompiledPluginEntry<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<&'a IdentitySpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<&'a MetadataSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_sync: Option<&'a LibrarySyncSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    ranking_profiles: &'a BTreeMap<String, RankingProfileSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    delivery_policies: &'a BTreeMap<String, DeliveryPolicySpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    profile_policy_overrides: &'a BTreeMap<String, PolicyBindingSpec>,
    #[serde(skip_serializing_if = "<[ClientVariantSpec]>::is_empty")]
    client_variants: &'a [ClientVariantSpec],
    #[serde(skip_serializing_if = "Option::is_none")]
    prewarm_threshold_percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presentation: Option<CompiledPresentationSection>,
}

#[derive(Debug, Serialize)]
struct CompiledServerSection<'a> {
    public_listen: String,
    ops_listen: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ops_auth_required: Option<bool>,
    ha_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    hot_reload: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    otel_endpoint: Option<&'a str>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    cors_allowed_origins: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    cookie_secure: Option<bool>,
}

#[derive(Debug, Serialize)]
struct CompiledDatabaseSection {
    postgres: CompiledPostgresSection,
}

#[derive(Debug, Serialize)]
struct CompiledPostgresSection {
    dsn_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_connections: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tls_mode: Option<PostgresTlsMode>,
}

#[derive(Debug, Serialize)]
struct CompiledSecuritySection {
    token_encryption_key_file: String,
    session_signing_key_file: String,
}

#[derive(Debug, Serialize)]
struct CompiledMediaRelaySection<'a> {
    public_base_url: &'a str,
    internal_base_url: String,
    control_listen: String,
    control_endpoint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    control_auth_token_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ticket_ttl_seconds: Option<u32>,
    ticket_signing_key_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revocation: Option<&'a MediaRelayRevocationSpec>,
}

#[derive(Debug, Serialize)]
struct CompiledPluginEntry<'a> {
    id: &'a str,
    endpoint: &'a str,
    categories: &'a [PluginCategory],
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_concurrency: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    circuit_breaker: Option<&'a CircuitBreakerSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    secret_files: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<&'a PluginOpaqueConfig>,
}

#[derive(Debug, Serialize)]
struct CompiledPresentationSection {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    catalog_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    smart_view_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shelf_files: Vec<String>,
}

pub(super) fn compile_server_config(
    instance: &SuyoriInstance,
    plugins: &[&SuyoriPlugin],
    has_catalogs: bool,
    has_smart_views: bool,
    has_shelves: bool,
) -> Result<String, OperatorError> {
    let mut violations = Vec::new();
    check_ha_and_topology(instance, &mut violations);
    check_unique_plugin_ids(plugins, &mut violations);
    if !violations.is_empty() {
        violations.sort();
        return Err(OperatorError::HaTopologyViolation { violations });
    }
    check_ranking_profiles(&instance.spec.ranking_profiles, plugins)?;
    check_policy_references(instance)?;

    let presentation = if has_catalogs || has_smart_views || has_shelves {
        Some(CompiledPresentationSection {
            catalog_files: if has_catalogs {
                vec!["./catalogs.yaml".to_owned()]
            } else {
                Vec::new()
            },
            smart_view_files: if has_smart_views {
                vec!["./smart-views.yaml".to_owned()]
            } else {
                Vec::new()
            },
            shelf_files: if has_shelves {
                vec!["./shelves.yaml".to_owned()]
            } else {
                Vec::new()
            },
        })
    } else {
        None
    };

    let compiled_plugins = plugins
        .iter()
        .map(|plugin| CompiledPluginEntry {
            id: &plugin.spec.plugin_id,
            endpoint: &plugin.spec.endpoint,
            categories: &plugin.spec.categories,
            enabled: plugin.spec.enabled,
            timeout_ms: plugin.spec.timeout_ms,
            max_concurrency: plugin.spec.max_concurrency,
            circuit_breaker: plugin.spec.circuit_breaker.as_ref(),
            secret_files: &plugin.spec.secret_files,
            config: plugin.spec.config.as_ref(),
        })
        .collect();

    let instance_name = instance.metadata.name.as_deref().unwrap_or("");
    let media_relay = instance
        .spec
        .media_relay
        .as_ref()
        .map(|relay| CompiledMediaRelaySection {
            public_base_url: &relay.public_base_url,
            internal_base_url: relay
                .internal_base_url
                .as_deref()
                .map(str::to_owned)
                .unwrap_or_else(|| default_relay_internal_base_url(instance_name, relay.port)),
            control_listen: format!("0.0.0.0:{}", relay.control_port),
            control_endpoint: relay
                .control_endpoint
                .as_deref()
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    default_relay_control_endpoint(instance_name, relay.control_port)
                }),
            control_auth_token_file: relay
                .ticket_signing_secret_ref
                .control_auth_token_key
                .as_deref()
                .map(|key| format!("file://{MEDIA_RELAY_SECRET_MOUNT_PATH}/{key}")),
            ticket_ttl_seconds: relay.ticket_ttl_seconds,
            ticket_signing_key_file: format!(
                "file://{MEDIA_RELAY_SECRET_MOUNT_PATH}/{}",
                relay.ticket_signing_secret_ref.ticket_signing_key
            ),
            revocation: relay.revocation.as_ref(),
        });

    let server_cfg = CompiledServerConfig {
        api_version: "suyori.io/v1",
        kind: "ServerConfig",
        server: CompiledServerSection {
            public_listen: format!("0.0.0.0:{}", instance.spec.public_port),
            ops_listen: format!("0.0.0.0:{}", instance.spec.ops_port),
            ops_auth_required: instance.spec.ops_auth_required,
            ha_mode: instance.spec.ha_mode,
            hot_reload: instance.spec.hot_reload,
            otel_endpoint: instance.spec.otel_endpoint.as_deref(),
            cors_allowed_origins: &instance.spec.cors_allowed_origins,
            cookie_secure: instance.spec.cookie_secure,
        },
        database: CompiledDatabaseSection {
            postgres: CompiledPostgresSection {
                dsn_file: format!(
                    "file://{POSTGRES_SECRET_MOUNT_PATH}/{}",
                    instance.spec.postgres_secret_ref.dsn_key
                ),
                max_connections: instance.spec.postgres_secret_ref.max_connections,
                tls_mode: instance.spec.postgres_secret_ref.tls_mode,
            },
        },
        security: CompiledSecuritySection {
            token_encryption_key_file: format!(
                "file://{SECURITY_SECRET_MOUNT_PATH}/{}",
                instance.spec.security_secret_ref.token_encryption_key
            ),
            session_signing_key_file: format!(
                "file://{SECURITY_SECRET_MOUNT_PATH}/{}",
                instance.spec.security_secret_ref.session_signing_key
            ),
        },
        media_relay,
        infrastructure: &instance.spec.infrastructure,
        plugins: compiled_plugins,
        identity: instance.spec.identity.as_ref(),
        metadata: instance.spec.metadata.as_ref(),
        library_sync: instance.spec.library_sync.as_ref(),
        ranking_profiles: &instance.spec.ranking_profiles,
        delivery_policies: &instance.spec.delivery_policies,
        profile_policy_overrides: &instance.spec.profile_policy_overrides,
        client_variants: &instance.spec.client_variants,
        prewarm_threshold_percent: instance.spec.prewarm_threshold_percent,
        presentation,
    };

    let json_value = serde_json::to_value(&server_cfg)?;
    validate_json_value(SchemaKind::ServerConfig, &json_value)?;

    let yaml = serde_norway::to_string(&server_cfg)?;
    validate_yaml_document(SchemaKind::ServerConfig, &yaml)?;
    Ok(yaml)
}

fn check_ha_and_topology(instance: &SuyoriInstance, violations: &mut Vec<String>) {
    let infra = &instance.spec.infrastructure;
    let backends = [
        ("event_bus", &infra.event_bus),
        ("distributed_cache", &infra.distributed_cache),
        ("presence_store", &infra.presence_store),
        ("lease_coordinator", &infra.lease_coordinator),
    ];

    if instance.spec.ha_mode {
        for (subsystem, spec) in backends {
            if spec.backend == InfraBackendKind::InMemory {
                violations.push(format!(
                    "ha-topology: ha_mode=true rejects 'in_memory' backend for infrastructure.{subsystem}"
                ));
            }
        }
    }

    for (subsystem, spec) in backends {
        if spec.backend.requires_endpoint()
            && spec
                .endpoint
                .as_deref()
                .is_none_or(|ep| ep.trim().is_empty())
        {
            violations.push(format!(
                "ha-topology: infrastructure.{subsystem} backend '{}' requires a non-empty 'endpoint'",
                spec.backend.as_str()
            ));
        }
    }

    if infra.outbox_queue.backend == OutboxQueueBackend::Nats
        && infra
            .outbox_queue
            .endpoint
            .as_deref()
            .is_none_or(|ep| ep.trim().is_empty())
    {
        violations.push(
            "ha-topology: infrastructure.outbox_queue backend 'nats' requires a non-empty 'endpoint'"
                .to_owned(),
        );
    }
}

fn check_unique_plugin_ids(plugins: &[&SuyoriPlugin], violations: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for (index, plugin) in plugins.iter().enumerate() {
        if !seen.insert(plugin.spec.plugin_id.as_str()) {
            violations.push(format!("semantic: duplicate plugin_id at plugins[{index}]"));
        }
    }
}

fn check_ranking_profiles(
    profiles: &BTreeMap<String, RankingProfileSpec>,
    plugins: &[&SuyoriPlugin],
) -> Result<(), OperatorError> {
    // A disabled indexer is still configured and may have a budget ready for re-enabling.
    let indexers: BTreeSet<_> = plugins
        .iter()
        .filter(|plugin| plugin.spec.categories.contains(&PluginCategory::Indexer))
        .map(|plugin| plugin.spec.plugin_id.as_str())
        .collect();
    for profile in profiles.values() {
        if let (Some(min), Some(max)) = (
            profile.min_episode_size_bytes,
            profile.max_episode_size_bytes,
        ) && min > max
        {
            return Err(OperatorError::InvalidInstance(
                "A ranking profile's min_episode_size_bytes exceeds max_episode_size_bytes".into(),
            ));
        }
        if let (Some(min), Some(max)) = (profile.min_bitrate_kbps, profile.max_bitrate_kbps)
            && min > max
        {
            return Err(OperatorError::InvalidInstance(
                "A ranking profile's min_bitrate_kbps exceeds max_bitrate_kbps".into(),
            ));
        }
        if profile
            .indexer_budgets
            .keys()
            .any(|id| !indexers.contains(id.as_str()))
        {
            return Err(OperatorError::InvalidInstance(
                "Each indexer_budgets key must name an indexer on this instance".into(),
            ));
        }
    }
    Ok(())
}

fn check_policy_references(instance: &SuyoriInstance) -> Result<(), OperatorError> {
    let ranking_profiles = &instance.spec.ranking_profiles;
    let delivery_policies = &instance.spec.delivery_policies;

    let validate = |section: &str, rank: Option<&str>, delivery: Option<&str>| {
        if let Some(id) = rank
            && !ranking_profiles.contains_key(id)
        {
            return Err(OperatorError::InvalidInstance(format!(
                "unknown ranking_profile reference in {section}"
            )));
        }
        if let Some(id) = delivery
            && !delivery_policies.contains_key(id)
        {
            return Err(OperatorError::InvalidInstance(format!(
                "unknown delivery_policy reference in {section}"
            )));
        }
        Ok(())
    };

    if let Some(rbac) = instance
        .spec
        .identity
        .as_ref()
        .and_then(|identity| identity.rbac.as_ref())
    {
        for role in rbac.roles.values() {
            validate(
                "identity.rbac.roles",
                role.ranking_profile.as_deref(),
                role.delivery_policy.as_deref(),
            )?;
        }
    }

    for binding in instance.spec.profile_policy_overrides.values() {
        validate(
            "profile_policy_overrides",
            binding.ranking_profile.as_deref(),
            binding.delivery_policy.as_deref(),
        )?;
    }

    let mut seen_variant_ids = BTreeSet::new();
    for (index, variant) in instance.spec.client_variants.iter().enumerate() {
        if !seen_variant_ids.insert(variant.id.as_str()) {
            return Err(OperatorError::InvalidInstance(format!(
                "duplicate id at client_variants[{index}].id"
            )));
        }
        validate(
            &format!("client_variants[{index}]"),
            variant.ranking_profile.as_deref(),
            variant.delivery_policy.as_deref(),
        )?;
    }

    Ok(())
}
