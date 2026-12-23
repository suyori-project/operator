use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    /// Deprecated in v1.1: Core mediates all client delivery through `/media/` using
    /// `DELIVERY_MODE_DIRECT_STREAM`. Retained for v1.0 schema compatibility.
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
    /// Optional upper bound in kilobits per second for video transcoding workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 4294967295_u32))]
    pub max_video_bitrate_kbps: Option<u32>,
    /// Maximum candidate resolution and failover attempts permitted per `ResolvePlayback` request (`1..=20`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 20))]
    pub max_failover_attempts: Option<u32>,
    /// Total wall-clock budget in milliseconds for a single `ResolvePlayback` negotiation sequence (`100..=120000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 100, max = 120000))]
    pub resolution_deadline_ms: Option<u32>,
}

/// Operator policy bindings replacing role defaults for a profile (`profile_policy_overrides.*`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct PolicyBindingSpec {
    /// Optional release ranking profile identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranking_profile: Option<String>,
    /// Optional playback delivery policy identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_policy: Option<String>,
}

/// Client trait conditions matched against a request for a [`ClientVariantSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ClientVariantMatchSpec {
    /// Exact `ClientCapabilities.platform` match (ASCII case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    /// Exact `ClientCapabilities.player_engine` match (ASCII case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_engine: Option<String>,
    /// Literal substring match against the HTTP `User-Agent` header (ASCII case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent_contains: Option<String>,
}

/// First-match client-specific policy narrowing rule matching `ServerConfig.client_variants[]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientVariantSpec {
    /// Unique variant identifier (`^[a-z][a-z0-9_-]{1,62}$`).
    pub id: String,
    /// Client traits that must all match for this variant to apply.
    #[serde(rename = "match")]
    pub conditions: ClientVariantMatchSpec,
    /// Optional release ranking profile identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranking_profile: Option<String>,
    /// Optional playback delivery policy identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_policy: Option<String>,
}
