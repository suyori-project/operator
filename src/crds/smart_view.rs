use std::borrow::Cow;

#[cfg(doc)]
use super::SuyoriInstance;
use kube::CustomResource;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Specification for declarative SmartView definitions (`SuyoriSmartView`).
#[derive(CustomResource, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "suyori.io",
    version = "v1alpha1",
    kind = "SuyoriSmartView",
    namespaced,
    shortname = "ssv",
    printcolumn = r#"{"name":"Instance","type":"string","jsonPath":".spec.instance_ref"}"#
)]
pub struct SuyoriSmartViewSpec {
    /// Name of the target [`SuyoriInstance`] in the same namespace.
    pub instance_ref: String,
    /// One or more SmartView definitions matching Suyori v1 `SmartViewBundle`.
    pub views: Vec<SmartViewDefinition>,
}

/// Media domain scope for a SmartView.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartViewDomain {
    /// Anime entries only.
    Anime,
    /// Television show entries only.
    Show,
    /// Movie entries only.
    Movie,
    /// Mixed media domains.
    Mixed,
}

/// Declared usage surface for a SmartView.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartViewUse {
    /// Home screen presentation shelf.
    Home,
    /// Discovery hub browsing.
    Discovery,
    /// User collection view.
    Collection,
    /// Notification trigger feed.
    Notification,
    /// Automation workflow trigger.
    Automation,
}

/// Optional built-in SmartView evaluation strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartViewBuiltin {
    /// In-progress resume items.
    ContinueWatching,
    /// Next unwatched aired episode items.
    NextUp,
    /// Sequels whose prequel is completed and not yet in the library.
    MissedSequels,
    /// Alternate spelling of `missed_sequels` preserved when rendering the bundle.
    SequelsMissed,
    /// Aired same-domain sequels of finished entries, including planned and unadded sequels.
    SequelsYouMissed,
    /// Library entries marked as planned for viewing.
    PlanToWatch,
}

/// Deduplication key for SmartView query results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeduplicateBy {
    /// Deduplicate per canonical media ID.
    CanonicalId,
    /// Deduplicate by franchise root entry.
    FranchiseRoot,
}

/// Allowed sort fields for SmartView results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SmartViewSortField {
    /// Sort by computed weighted score.
    #[serde(rename = "computed_score")]
    ComputedScore,
    /// Sort by library entry update timestamp.
    #[serde(rename = "library.updated_at")]
    LibraryUpdatedAt,
    /// Sort by most recent watch activity timestamp.
    #[serde(rename = "library.last_watched_at")]
    LibraryLastWatchedAt,
    /// Sort by profile library score.
    #[serde(rename = "library.score")]
    LibraryScore,
    /// Sort by community rating score.
    #[serde(rename = "media.community_score")]
    MediaCommunityScore,
    /// Sort by release year.
    #[serde(rename = "media.release_year")]
    MediaReleaseYear,
    /// Sort by start/release date.
    #[serde(rename = "media.started_at")]
    MediaStartedAt,
    /// Sort alphabetically by canonical title.
    #[serde(rename = "media.title")]
    MediaTitle,
    /// Sort by upstream catalog rank.
    #[serde(rename = "catalog.rank")]
    CatalogRank,
}

/// Sort direction (`asc` or `desc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    /// Ascending order.
    Asc,
    /// Descending order.
    Desc,
}

/// Typed field selector for leaf [`Predicate::Field`] nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum PredicateField {
    /// Media domain (`anime`, `show`, `movie`).
    #[serde(rename = "media.domain")]
    MediaDomain,
    /// Anime format (`tv`, `movie`, `ova`, etc.).
    #[serde(rename = "media.anime_format")]
    MediaAnimeFormat,
    /// Release status (`releasing`, `finished`, etc.).
    #[serde(rename = "media.release_status")]
    MediaReleaseStatus,
    /// Release year integer.
    #[serde(rename = "media.release_year")]
    MediaReleaseYear,
    /// Genre list.
    #[serde(rename = "media.genres")]
    MediaGenres,
    /// Tag list.
    #[serde(rename = "media.tags")]
    MediaTags,
    /// Studio list.
    #[serde(rename = "media.studios")]
    MediaStudios,
    /// Community score number.
    #[serde(rename = "media.community_score")]
    MediaCommunityScore,
    /// Adult content flag.
    #[serde(rename = "media.is_adult")]
    MediaIsAdult,
    /// Whether the media has unaired episodes.
    #[serde(rename = "media.has_unaired_episodes")]
    MediaHasUnairedEpisodes,
    /// Whether the media is present in the profile library.
    #[serde(rename = "library.in_library")]
    LibraryInLibrary,
    /// Profile library status.
    #[serde(rename = "library.status")]
    LibraryStatus,
    /// Profile library score.
    #[serde(rename = "library.score")]
    LibraryScore,
    /// Watched episode progress count.
    #[serde(rename = "library.progress_count")]
    LibraryProgressCount,
    /// Rewatch count.
    #[serde(rename = "library.rewatch_count")]
    LibraryRewatchCount,
    /// Whether unwatched aired episodes remain.
    #[serde(rename = "library.has_unwatched_aired_episodes")]
    LibraryHasUnwatchedAiredEpisodes,
    /// Elapsed days since last watched.
    #[serde(rename = "library.days_since_last_watched")]
    LibraryDaysSinceLastWatched,
    /// Profile custom list memberships.
    #[serde(rename = "library.custom_lists")]
    LibraryCustomLists,
}

/// Comparison operator for leaf [`Predicate::Field`] nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PredicateOp {
    /// Equality (`==`).
    Eq,
    /// Inequality (`!=`).
    Ne,
    /// Set membership (`in`).
    In,
    /// Negated set membership (`not_in`).
    NotIn,
    /// Strictly greater than (`>`).
    Gt,
    /// Greater than or equal (`>=`).
    Gte,
    /// Strictly less than (`<`).
    Lt,
    /// Less than or equal (`<=`).
    Lte,
    /// Collection/substring containment (`contains`).
    Contains,
    /// Null check (`is_null`).
    IsNull,
}

/// Canonical media relation edge type for [`RelationExistsPredicate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationType {
    /// Direct or transitive prequel.
    Prequel,
    /// Direct or transitive sequel.
    Sequel,
    /// Side story.
    SideStory,
    /// Spin-off work.
    SpinOff,
    /// Adaptation relation.
    Adaptation,
    /// Parent work.
    Parent,
    /// Summary or compilation.
    Summary,
    /// Alternative version/setting.
    Alternative,
    /// Collection membership.
    Collection,
}

/// Graph relation traversal predicate inside [`Predicate::RelationExists`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelationExistsPredicate {
    /// Relation edge type to traverse.
    pub relation_type: RelationType,
    /// Optional maximum traversal depth (1..=5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u32>,
    /// Nested predicate evaluated on related media entries.
    #[serde(rename = "where")]
    pub where_clause: Box<Predicate>,
}

/// Recursive SmartView predicate AST matching Suyori v1 `smart-view-bundle.schema.json`.
///
/// Emits a non-recursive Kubernetes structural schema (`x-kubernetes-preserve-unknown-fields: true`)
/// because `apiextensions.k8s.io/v1` forbids recursive `$ref` in CRD OpenAPI schemas; the operator
/// compiler performs full Draft 2020-12 schema validation against `smart-view-bundle.schema.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Predicate {
    /// Logical conjunction (`all` child predicates must hold).
    All {
        /// Non-empty list of child predicates.
        all: Vec<Predicate>,
    },
    /// Logical disjunction (`any` child predicate must hold).
    Any {
        /// Non-empty list of child predicates.
        any: Vec<Predicate>,
    },
    /// Logical negation (`not`).
    Not {
        /// Negated child predicate.
        not: Box<Predicate>,
    },
    /// Relation graph traversal (`relation_exists`).
    RelationExists {
        /// Traversal specification.
        relation_exists: RelationExistsPredicate,
    },
    /// Membership in another SmartView (`in_view`).
    InView {
        /// Referenced SmartView ID.
        in_view: String,
    },
    /// Typed leaf field comparison (`field`, `op`, optional `value`).
    Field {
        /// Typed field selector.
        field: PredicateField,
        /// Comparison operator.
        op: PredicateOp,
        /// Operand JSON value (scalar, array, or null).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
}

impl JsonSchema for Predicate {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Predicate")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "x-kubernetes-preserve-unknown-fields": true
        })
    }
}

/// Weighted scoring rule inside a SmartView definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SmartViewScoringRule {
    /// Predicate triggering this score adjustment.
    pub when: Predicate,
    /// Numeric score weight added when `when` matches.
    pub weight: f64,
}

/// Sort rule inside a SmartView definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SmartViewSortRule {
    /// Field to sort by.
    pub by: SmartViewSortField,
    /// Sort direction.
    pub direction: SortDirection,
}

/// Single SmartView definition matching Suyori v1 `SmartViewBundle.views[]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SmartViewDefinition {
    /// Stable SmartView identifier (`^[a-z][a-z0-9_-]{1,62}$`).
    pub id: String,
    /// Display title.
    pub title: String,
    /// Target media domain.
    pub domain: SmartViewDomain,
    /// Declared usage surfaces (non-empty, unique).
    pub uses: Vec<SmartViewUse>,
    /// Optional built-in evaluation helper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin: Option<SmartViewBuiltin>,
    /// Optional base catalog identifier to filter from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_catalog_ref: Option<String>,
    /// Optional base SmartView identifier to compose from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_view_ref: Option<String>,
    /// Optional root filter predicate AST.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Predicate>,
    /// Optional weighted scoring rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scoring: Vec<SmartViewScoringRule>,
    /// Optional multi-key sort order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<SmartViewSortRule>,
    /// Optional deduplication mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deduplicate_by: Option<DeduplicateBy>,
    /// Optional result cap (1..=500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}
