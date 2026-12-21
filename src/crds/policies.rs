use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Identity provider and RBAC specification matching `ServerConfig.identity`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct IdentitySpec {
    /// Secret file authorizing incoming SCIM requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scim_bearer_token_file: Option<String>,
    /// Default identity plugin identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_provider_plugin_id: Option<String>,
    /// Whether users may connect tracker OAuth tokens self-service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_service_tracker_oauth: Option<bool>,
    /// Role definitions and external IdP group-to-role mappings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rbac: Option<RbacSpec>,
}

/// Role-based access control specification.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct RbacSpec {
    /// Named RBAC role policies.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub roles: BTreeMap<String, RbacRoleSpec>,
    /// Mapping from external identity groups to Suyori role names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_mappings: BTreeMap<String, Vec<String>>,
}

/// Permissions and defaults attached to a single RBAC role.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct RbacRoleSpec {
    /// Whether the role may access read-only `OpsService` endpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops_read: Option<bool>,
    /// Whether the role may create multiple viewing profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_profile: Option<bool>,
    /// Maximum viewing profiles permitted (1..=20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_profiles: Option<u32>,
    /// Whether the role may host Watch-Together sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_together_host: Option<bool>,
    /// Default ranking profile identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranking_profile: Option<String>,
    /// Default playback delivery policy identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_policy: Option<String>,
}

/// Metadata cache TTLs and per-domain field precedence configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct MetadataSpec {
    /// Fresh cache lifetime in seconds (>= 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_ttl_seconds: Option<u32>,
    /// Stale-while-revalidate window in seconds (>= 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_while_revalidate_seconds: Option<u32>,
    /// Per-domain metadata plugin precedence chains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_precedence: Option<DomainPrecedenceSpec>,
}

/// Per-domain metadata precedence rules.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct DomainPrecedenceSpec {
    /// Precedence rules for the `anime` domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anime: Option<MetadataPrecedenceSpec>,
    /// Precedence rules for the `show` domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<MetadataPrecedenceSpec>,
    /// Precedence rules for the `movie` domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movie: Option<MetadataPrecedenceSpec>,
}

/// Ordered plugin ID precedence lists for canonical metadata fields.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct MetadataPrecedenceSpec {
    /// Ordered plugin IDs for title resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<String>,
    /// Ordered plugin IDs for synopsis resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub synopses: Vec<String>,
    /// Ordered plugin IDs for episode guide resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub episodes: Vec<String>,
    /// Ordered plugin IDs for franchise/relation graph resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<String>,
    /// Ordered plugin IDs for artwork resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artwork: Vec<String>,
}

/// Media domain selector matching Suyori v1 `mediaDomain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaDomain {
    /// Anime domain.
    Anime,
    /// Television show domain.
    Show,
    /// Film / movie domain.
    Movie,
}

/// Library 3-way synchronization settings.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct LibrarySyncSpec {
    /// Background polling interval in seconds (>= 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_seconds: Option<u32>,
    /// Configured tracker synchronization bindings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trackers: Vec<TrackerSyncSpec>,
}

/// Tracker synchronization direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerSyncRole {
    /// Pull remote updates and push local progress.
    Bidirectional,
    /// Push local progress only.
    PushOnly,
    /// Pull remote updates only.
    PullOnly,
}

/// Conflict resolution policy for 3-way library sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackerConflictPolicy {
    /// Preserve highest progress and merge non-destructively.
    NonRegressiveMerge,
    /// Prefer local canonical state on conflict.
    PreferLocal,
    /// Prefer remote tracker state on conflict.
    PreferRemote,
    /// Hold conflicting updates for explicit review.
    ManualReview,
}

/// Handling strategy when a remote tracker lacks a canonical status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnsupportedStatusStrategy {
    /// Skip pushing the unsupported status field while syncing other fields.
    SkipStatusPush,
    /// Map the unsupported status via `status_fallback_map`.
    MapToFallback,
}

/// Canonical library entry status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryStatus {
    /// Actively watching.
    Watching,
    /// Rewatching previously completed item.
    Rewatching,
    /// Temporarily paused.
    Paused,
    /// Completed watching.
    Completed,
    /// Planned to watch.
    PlanToWatch,
    /// Dropped.
    Dropped,
}

/// Single tracker sync binding inside [`LibrarySyncSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrackerSyncSpec {
    /// Identifier of the registered library plugin.
    pub plugin_id: String,
    /// Media domains synchronized with this tracker.
    pub domains: Vec<MediaDomain>,
    /// Direction of synchronization.
    pub sync_role: TrackerSyncRole,
    /// Optional conflict resolution policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_policy: Option<TrackerConflictPolicy>,
    /// Optional unsupported status handling strategy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsupported_status_strategy: Option<UnsupportedStatusStrategy>,
    /// Optional status fallback translation table.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub status_fallback_map: BTreeMap<String, LibraryStatus>,
}

/// Allowed candidate retrieval protocols for ranking profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllowedProtocol {
    /// BitTorrent protocol.
    Bittorrent,
    /// Usenet NZB protocol.
    UsenetNzb,
    /// Direct HTTP/HTTPS stream.
    HttpDirect,
    /// Local or mounted storage path.
    StoragePath,
}

/// Search deadline for one configured indexer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexerBudgetSpec {
    /// Search timeout in milliseconds. A shorter plugin timeout still applies.
    #[schemars(range(min = 100, max = 120000))]
    pub timeout_ms: u32,
}

/// Candidate ranking profile matching `ServerConfig.ranking_profiles.*`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct RankingProfileSpec {
    /// Restrict resolution to already-cached or immediately available items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_only: Option<bool>,
    /// Optional upper bound on candidate file size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_bytes: Option<u64>,
    /// Reject releases with any listed trait, such as `cam`, `hardsub` or `dv_only`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(inner(regex(pattern = "^[a-z][a-z0-9_.-]{0,63}$")))]
    pub exclude_tags: Vec<String>,
    /// Audio language tags in preference order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(inner(regex(pattern = "^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$")))]
    pub preferred_audio_languages: Vec<String>,
    /// Subtitle language tags in preference order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(inner(regex(pattern = "^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$")))]
    pub preferred_subtitle_languages: Vec<String>,
    /// Release groups in preference order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(inner(length(max = 128), regex(pattern = r"^\S([^\r\n\t]*\S)?$")))]
    pub preferred_groups: Vec<String>,
    /// Reject these release groups even when preferred.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(inner(length(max = 128), regex(pattern = r"^\S([^\r\n\t]*\S)?$")))]
    pub blocked_groups: Vec<String>,
    /// Inclusive lower bound on known bytes per episode or film.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub min_episode_size_bytes: Option<u64>,
    /// Inclusive upper bound per episode or film. The whole-release limit also applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_episode_size_bytes: Option<u64>,
    /// Inclusive minimum known bitrate in kilobits per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 4294967295_u32))]
    pub min_bitrate_kbps: Option<u32>,
    /// Inclusive maximum known bitrate in kilobits per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 4294967295_u32))]
    pub max_bitrate_kbps: Option<u32>,
    /// Discovery result cache lifetime. Zero disables reuse. Omit for Core's default of 180 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 3600))]
    pub discovery_cache_ttl_seconds: Option<u32>,
    /// Search deadlines keyed by the plugin ID of an indexer on this instance.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub indexer_budgets: BTreeMap<String, IndexerBudgetSpec>,
    /// Permitted source/delivery protocols.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_protocols: Vec<AllowedProtocol>,
    /// Named declarative rule packs applied during ranking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule_packs: Vec<String>,
    /// Integer weights assigned to release-intelligence signals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub signal_weights: BTreeMap<String, i64>,
}

/// Hardware acceleration backend preferences for playback transforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HwAccelKind {
    /// Intel Quick Sync Video.
    Qsv,
    /// Video Acceleration API (VA-API).
    Vaapi,
    /// NVIDIA NVENC.
    Nvenc,
    /// Software-only (no hardware acceleration).
    None,
}

/// Playback delivery policy matching `ServerConfig.delivery_policies.*`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct DeliveryPolicySpec {
    /// Prefer direct redirect/URL playback whenever client capabilities permit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefer_direct_redirect: Option<bool>,
    /// Allow lossless container remuxing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_lossless_remux: Option<bool>,
    /// Allow audio-only transcoding when needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_audio_transcode: Option<bool>,
    /// Allow video transcoding as a last resort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_video_transcode: Option<bool>,
    /// Preserve ASS/SSA styled subtitles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_ass_subtitles: Option<bool>,
    /// Preserve embedded subtitle fonts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_embedded_fonts: Option<bool>,
    /// Preserve chapter markers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_chapters: Option<bool>,
    /// Preserve HDR metadata during delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_hdr_metadata: Option<bool>,
    /// Ordered hardware acceleration preferences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred_hw_accel: Vec<HwAccelKind>,
    /// Maximum concurrent playback transforms allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_transforms: Option<u32>,
}
