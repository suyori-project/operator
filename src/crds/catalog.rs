use std::borrow::Cow;
use std::collections::BTreeMap;

use super::MediaDomain;
#[cfg(doc)]
use super::SuyoriInstance;
use kube::CustomResource;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// Specification for declarative catalog definitions (`SuyoriCatalog`).
#[derive(CustomResource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "suyori.io",
    version = "v1alpha1",
    kind = "SuyoriCatalog",
    namespaced,
    shortname = "sct",
    printcolumn = r#"{"name":"Instance","type":"string","jsonPath":".spec.instance_ref"}"#
)]
pub struct SuyoriCatalogSpec {
    /// Name of the target [`SuyoriInstance`] in the same namespace.
    pub instance_ref: String,
    /// One or more catalog definitions matching Suyori v1 `CatalogBundle`.
    pub catalogs: Vec<CatalogDefinitionSpec>,
}

/// Library statuses accepted as recommendation seeds in [`CatalogSourceSpec::PluginRecommendation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSeedStatus {
    /// Actively watching entries.
    Watching,
    /// Rewatching previously completed entries.
    Rewatching,
    /// Completed entries.
    Completed,
}

/// Backing source for a [`CatalogDefinitionSpec`].
///
/// Emits a flat Kubernetes structural schema because `apiextensions.k8s.io/v1` forbids
/// `properties` or `const` inside `oneOf` branches; the operator compiler validates every
/// compiled bundle against `catalog-bundle.schema.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CatalogSourceSpec {
    /// External catalog feed exposed by a `catalog` plugin.
    PluginCatalog {
        /// Identifier of the registered `catalog` plugin.
        plugin_id: String,
        /// Remote catalog identifier exposed by the plugin.
        remote_catalog_id: String,
        /// Optional static key-value filter map forwarded to the plugin.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        filters: BTreeMap<String, String>,
    },
    /// Recommendation feed exposed by a `recommendation` plugin.
    PluginRecommendation {
        /// Identifier of the registered `recommendation` plugin.
        plugin_id: String,
        /// Optional library statuses used as recommendation seeds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seed_statuses: Vec<CatalogSeedStatus>,
        /// Optional minimum seed library score (0..=100).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_seed_score: Option<u32>,
    },
    /// Local canonical media catalog backed directly by Core's database.
    LocalCanonical,
}

impl JsonSchema for CatalogSourceSpec {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("CatalogSourceSpec")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "required": ["type"],
            "properties": {
                "type": {
                    "type": "string",
                    "description": "Catalog source kind (`plugin_catalog`, `plugin_recommendation`, or `local_canonical`).",
                    "enum": ["plugin_catalog", "plugin_recommendation", "local_canonical"]
                },
                "plugin_id": {
                    "type": "string",
                    "description": "Registered plugin identifier for `plugin_catalog` or `plugin_recommendation` sources."
                },
                "remote_catalog_id": {
                    "type": "string",
                    "description": "Remote catalog identifier exposed by a `plugin_catalog` plugin."
                },
                "filters": {
                    "type": "object",
                    "description": "Optional static key-value filters forwarded to a `plugin_catalog` plugin.",
                    "additionalProperties": {
                        "type": "string"
                    }
                },
                "seed_statuses": {
                    "type": "array",
                    "description": "Optional library statuses used as recommendation seeds.",
                    "items": {
                        "type": "string",
                        "enum": ["watching", "rewatching", "completed"]
                    }
                },
                "min_seed_score": {
                    "type": "integer",
                    "format": "uint32",
                    "minimum": 0,
                    "maximum": 100,
                    "nullable": true,
                    "description": "Optional minimum normalized seed score (0..=100) for `plugin_recommendation`."
                }
            }
        })
    }
}

/// Single catalog definition matching Suyori v1 `CatalogBundle.catalogs[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogDefinitionSpec {
    /// Stable catalog identifier (`^[a-z][a-z0-9_-]{1,62}$`).
    pub id: String,
    /// Display title rendered for this catalog.
    pub title: String,
    /// Target media domain (`anime`, `show`, or `movie`).
    pub domain: MediaDomain,
    /// Fresh cache lifetime in seconds (>= 30; Core defaults to 1800).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 30))]
    pub cache_ttl_seconds: Option<u32>,
    /// Stale-while-revalidate window in seconds (>= 60; Core defaults to 86400).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 60))]
    pub stale_while_revalidate_seconds: Option<u32>,
    /// Backing catalog source configuration.
    pub source: CatalogSourceSpec,
}
