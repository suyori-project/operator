use std::borrow::Cow;
use std::collections::BTreeMap;

#[cfg(doc)]
use super::SuyoriInstance;
use kube::CustomResource;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const fn default_true() -> bool {
    true
}

/// Specification for an out-of-process ConnectRPC plugin (`SuyoriPlugin`).
#[derive(CustomResource, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "suyori.io",
    version = "v1alpha1",
    kind = "SuyoriPlugin",
    namespaced,
    shortname = "sp",
    printcolumn = r#"{"name":"Instance","type":"string","jsonPath":".spec.instance_ref"}"#,
    printcolumn = r#"{"name":"PluginID","type":"string","jsonPath":".spec.plugin_id"}"#,
    printcolumn = r#"{"name":"Enabled","type":"boolean","jsonPath":".spec.enabled"}"#
)]
pub struct SuyoriPluginSpec {
    /// Name of the target [`SuyoriInstance`] in the same namespace.
    pub instance_ref: String,
    /// Stable canonical plugin identifier (`^[a-z][a-z0-9_-]{1,62}$`).
    pub plugin_id: String,
    /// ConnectRPC endpoint (`http://...`, `https://...`, or `unix://...`).
    pub endpoint: String,
    /// Plugin capability categories implemented by this endpoint.
    pub categories: Vec<PluginCategory>,
    /// Whether the plugin is active in the compiled `ServerConfig`.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional per-RPC timeout in milliseconds (100..=120000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
    /// Optional maximum concurrent in-flight requests (1..=256).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    /// Optional circuit breaker parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_breaker: Option<CircuitBreakerSpec>,
    /// Map of logical secret names to `file:///run/secrets/<secret-name>/<key>` URIs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secret_files: BTreeMap<String, String>,
    /// Opaque plugin-specific configuration object validated via `PluginService.ValidateConfig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<PluginOpaqueConfig>,
}

/// Plugin capability category matching Suyori v1 `config.schema.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginCategory {
    /// Identity and authentication provider.
    Identity,
    /// External watch-list / library tracker.
    Library,
    /// Canonical media metadata provider.
    Metadata,
    /// Cross-provider identifier mapping provider.
    Mapping,
    /// External catalog feed provider.
    Catalog,
    /// Recommendation engine provider.
    Recommendation,
    /// Release search indexer.
    Indexer,
    /// Release intelligence and scoring signal provider.
    ReleaseIntelligence,
    /// Stream or acquisition source provider.
    Source,
    /// Local or remote storage backend provider.
    Storage,
    /// External subtitle search provider.
    Subtitles,
    /// Playback enrichment (markers, chapters, skip segments).
    PlaybackEnrichment,
    /// Media remux/transcode playback transform worker.
    PlaybackTransform,
    /// Outbound notification delivery provider.
    Notifications,
    /// External presence status publisher.
    Presence,
    /// Portable import/export format provider.
    ImportExport,
}

/// Per-plugin circuit breaker settings matching `ServerConfig.plugins[].circuit_breaker`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CircuitBreakerSpec {
    /// Consecutive failures before opening the circuit (>= 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_threshold: Option<u32>,
    /// Cooldown duration in seconds before half-open probes (>= 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown_seconds: Option<u32>,
}

/// Opaque JSON object configuration passed verbatim into `ServerConfig.plugins[].config`.
///
/// Uses `x-kubernetes-preserve-unknown-fields: true` so Kubernetes `apiextensions.k8s.io/v1`
/// structural CRD schemas allow arbitrary plugin-defined keys without schema rejection.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginOpaqueConfig(pub BTreeMap<String, Value>);

impl JsonSchema for PluginOpaqueConfig {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("PluginOpaqueConfig")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "x-kubernetes-preserve-unknown-fields": true
        })
    }
}
