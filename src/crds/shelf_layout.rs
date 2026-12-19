#[cfg(doc)]
use super::SuyoriInstance;
use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Specification for declarative presentation shelf layouts (`SuyoriShelfLayout`).
#[derive(CustomResource, Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "suyori.io",
    version = "v1alpha1",
    kind = "SuyoriShelfLayout",
    namespaced,
    shortname = "ssl",
    printcolumn = r#"{"name":"Instance","type":"string","jsonPath":".spec.instance_ref"}"#
)]
pub struct SuyoriShelfLayoutSpec {
    /// Name of the target [`SuyoriInstance`] in the same namespace.
    pub instance_ref: String,
    /// Profile customization policy for the compiled `ShelfBundle`.
    pub policy: ShelfPolicySpec,
    /// Placement layouts defining shelves on client surfaces.
    pub layouts: Vec<ShelfPlacementLayoutSpec>,
}

/// Profile customization policy matching `ShelfBundle.policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShelfPolicySpec {
    /// Whether individual profiles may pin, hide, or reorder unlocked shelves.
    pub allow_profile_overrides: bool,
    /// Shelf IDs locked by the operator regardless of profile overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked_shelf_ids: Vec<String>,
}

/// Target client screen placement matching `ShelfBundle.layouts[].placement`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ShelfPlacement {
    /// Main home screen.
    Home,
    /// Anime hub home screen.
    AnimeHome,
    /// Television shows hub home screen.
    ShowsHome,
    /// Movies hub home screen.
    MoviesHome,
    /// Discovery screen.
    Discover,
}

impl ShelfPlacement {
    /// Return the canonical placement string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::AnimeHome => "anime_home",
            Self::ShowsHome => "shows_home",
            Self::MoviesHome => "movies_home",
            Self::Discover => "discover",
        }
    }
}

/// Data source backing a presentation shelf (`smart_view_ref` or `catalog_ref`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ShelfSourceSpec {
    /// Populate the shelf from a declared SmartView ID.
    SmartViewRef {
        /// Identifier of the backing SmartView.
        smart_view_ref: String,
    },
    /// Populate the shelf from a declared Catalog ID.
    CatalogRef {
        /// Identifier of the backing Catalog.
        catalog_ref: String,
    },
}

/// Display behavior when a shelf evaluates to zero items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmptyBehavior {
    /// Omit the empty shelf from the rendered screen.
    Hide,
    /// Render an empty shelf placeholder.
    ShowEmpty,
}

/// Display behavior when a shelf's backing plugin or catalog is degraded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DegradedBehavior {
    /// Serve the last cached snapshot when available.
    ServeStale,
    /// Hide the shelf while degraded.
    Hide,
}

/// Single shelf entry inside a placement layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShelfDefinitionSpec {
    /// Stable shelf identifier (`^[a-z][a-z0-9_-]{1,62}$`).
    pub id: String,
    /// Display title rendered above the shelf.
    pub title: String,
    /// Backing SmartView or Catalog source.
    pub source: ShelfSourceSpec,
    /// Optional maximum item count (1..=100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    /// Optional list of earlier shelf IDs whose items should be deduplicated out of this shelf.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_items_from_shelves: Vec<String>,
    /// Optional RBAC roles permitted to see this shelf.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visible_to_roles: Vec<String>,
    /// Optional empty-state behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_behavior: Option<EmptyBehavior>,
    /// Optional degraded-source behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degraded_behavior: Option<DegradedBehavior>,
}

/// Placement layout grouping shelves for a single screen surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShelfPlacementLayoutSpec {
    /// Screen placement surface.
    pub placement: ShelfPlacement,
    /// Ordered shelves rendered on this placement.
    pub shelves: Vec<ShelfDefinitionSpec>,
}
