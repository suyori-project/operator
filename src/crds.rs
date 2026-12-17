//! Kubernetes Custom Resource Definitions (`suyori.io/v1alpha1`) for declarative Suyori management.
//!
//! Defines the four namespaced CRDs reconciled by `suyori-operator`:
//! - [`SuyoriInstance`]: Core server deployment, HA infrastructure, secret mounts, and domain policies.
//! - [`SuyoriPlugin`]: Out-of-process ConnectRPC plugin registration attached to a `SuyoriInstance`.
//! - [`SuyoriSmartView`]: Declarative SmartView predicate AST definitions compiled to `smart-views.yaml`.
//! - [`SuyoriShelfLayout`]: Declarative presentation shelf layouts compiled to `shelves.yaml`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::{CustomResource, CustomResourceExt};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::OperatorError;

/// Default container image for `suyori-core`.
pub const DEFAULT_CORE_IMAGE: &str = "ghcr.io/suyori-project/core:0.1.0";
/// Default Public Client API port.
pub const DEFAULT_PUBLIC_PORT: u16 = 8080;
/// Default isolated OpsService and `/metrics` port.
pub const DEFAULT_OPS_PORT: u16 = 9090;

const fn default_replicas() -> i32 {
    1
}

fn default_image() -> String {
    DEFAULT_CORE_IMAGE.to_owned()
}

const fn default_public_port() -> u16 {
    DEFAULT_PUBLIC_PORT
}

const fn default_ops_port() -> u16 {
    DEFAULT_OPS_PORT
}

const fn default_true() -> bool {
    true
}

fn default_postgres_dsn_key() -> String {
    "dsn".to_owned()
}

fn default_token_encryption_key() -> String {
    "token-kek".to_owned()
}

fn default_session_signing_key() -> String {
    "session-signing-key".to_owned()
}

// ---------------------------------------------------------------------------
// 1. SuyoriInstance
// ---------------------------------------------------------------------------

/// Specification for a declarative Suyori Core deployment (`SuyoriInstance`).
#[derive(CustomResource, Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "suyori.io",
    version = "v1alpha1",
    kind = "SuyoriInstance",
    namespaced,
    status = "SuyoriInstanceStatus",
    shortname = "suyori",
    printcolumn = r#"{"name":"Replicas","type":"integer","jsonPath":".spec.replicas"}"#,
    printcolumn = r#"{"name":"Ready","type":"integer","jsonPath":".status.ready_replicas"}"#,
    printcolumn = r#"{"name":"HA","type":"boolean","jsonPath":".spec.ha_mode"}"#,
    printcolumn = r#"{"name":"Phase","type":"string","jsonPath":".status.phase"}"#
)]
pub struct SuyoriInstanceSpec {
    /// Desired number of `suyori-core` pod replicas.
    #[serde(default = "default_replicas")]
    pub replicas: i32,
    /// Container image for `suyori-core`.
    #[serde(default = "default_image")]
    pub image: String,
    /// Enables high-availability fail-fast enforcement (rejects `in_memory` backends).
    #[serde(default)]
    pub ha_mode: bool,
    /// Optional hot-reload flag forwarded into `ServerConfig.server.hot_reload`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hot_reload: Option<bool>,
    /// Optional OpenTelemetry collector endpoint URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otel_endpoint: Option<String>,
    /// Reference to the Kubernetes Secret providing the PostgreSQL DSN file.
    pub postgres_secret_ref: PostgresSecretRef,
    /// Reference to the Kubernetes Secret providing encryption and session signing keys.
    pub security_secret_ref: SecuritySecretRef,
    /// Infrastructure backend wiring (event bus, client transport, cache, presence, outbox, leases).
    pub infrastructure: InfrastructureSpec,
    /// Isolated management and `/metrics` listener port (defaults to `9090`).
    #[serde(default = "default_ops_port")]
    pub ops_port: u16,
    /// Public Client API and WebSocket/SSE listener port (defaults to `8080`).
    #[serde(default = "default_public_port")]
    pub public_port: u16,
    /// Optional identity provider and RBAC configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<IdentitySpec>,
    /// Optional metadata caching and per-domain field precedence configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MetadataSpec>,
    /// Optional 3-way library sync configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_sync: Option<LibrarySyncSpec>,
    /// Named candidate ranking profiles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ranking_profiles: BTreeMap<String, RankingProfileSpec>,
    /// Named playback delivery policies.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub delivery_policies: BTreeMap<String, DeliveryPolicySpec>,
}

/// Lifecycle phase reported on [`SuyoriInstanceStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum InstancePhase {
    /// Initial or rolling reconciliation in progress.
    #[default]
    Pending,
    /// All desired replicas are ready and resources are reconciled.
    Ready,
    /// Resources are applied but fewer than desired replicas are ready.
    Degraded,
    /// Compilation, JSON Schema validation, or HA topology checks failed.
    InvalidConfig,
}

impl fmt::Display for InstancePhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => f.write_str("Pending"),
            Self::Ready => f.write_str("Ready"),
            Self::Degraded => f.write_str("Degraded"),
            Self::InvalidConfig => f.write_str("InvalidConfig"),
        }
    }
}

/// Observed reconciliation status of a [`SuyoriInstance`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct SuyoriInstanceStatus {
    /// Number of ready `suyori-core` pod replicas reported by the managed Deployment.
    #[serde(default)]
    pub ready_replicas: i32,
    /// Deterministic SHA-256 digest of the compiled ConfigMap payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_sha256: Option<String>,
    /// High-level reconciliation phase.
    #[serde(default)]
    pub phase: InstancePhase,
    /// Human-readable status or validation diagnostic message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Reference to a Kubernetes Secret storing the PostgreSQL DSN file and connection options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PostgresSecretRef {
    /// Kubernetes Secret name mounted read-only under `/run/secrets/postgres`.
    pub name: String,
    /// Key inside the Secret containing the PostgreSQL DSN (defaults to `dsn`).
    #[serde(default = "default_postgres_dsn_key")]
    pub dsn_key: String,
    /// Optional maximum PostgreSQL connection pool size (2..=500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_connections: Option<u32>,
    /// Optional PostgreSQL TLS verification mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_mode: Option<PostgresTlsMode>,
}

/// PostgreSQL TLS verification mode matching Suyori v1 `config.schema.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum PostgresTlsMode {
    /// Encrypt connection without certificate verification.
    #[serde(rename = "require")]
    Require,
    /// Verify server certificate against CA.
    #[serde(rename = "verify-ca")]
    VerifyCa,
    /// Verify server certificate and hostname against CA.
    #[serde(rename = "verify-full")]
    VerifyFull,
}

/// Reference to a Kubernetes Secret storing Suyori encryption and session signing key files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecuritySecretRef {
    /// Kubernetes Secret name mounted read-only under `/run/secrets/security`.
    pub name: String,
    /// Secret key holding the AEAD key encryption key (defaults to `token-kek`).
    #[serde(default = "default_token_encryption_key")]
    pub token_encryption_key: String,
    /// Secret key holding the session signing key (defaults to `session-signing-key`).
    #[serde(default = "default_session_signing_key")]
    pub session_signing_key: String,
}

/// Infrastructure backend wiring matching Suyori v1 `ServerConfig.infrastructure`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InfrastructureSpec {
    /// Event bus backend (`postgres`, `in_memory`, `valkey`, `redis`, `nats`).
    pub event_bus: InfraBackendSpec,
    /// Client push transport configuration (`websocket`, `sse`, `websocket_and_sse`).
    pub client_transport: ClientTransportSpec,
    /// Distributed cache backend.
    pub distributed_cache: InfraBackendSpec,
    /// Live presence and Watch-Together state store backend.
    pub presence_store: InfraBackendSpec,
    /// Transactional outbox queue backend (`postgres` or `nats`).
    pub outbox_queue: OutboxQueueSpec,
    /// Distributed leader/lease coordinator backend.
    pub lease_coordinator: InfraBackendSpec,
}

/// Supported backends for general Suyori infrastructure subsystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InfraBackendKind {
    /// PostgreSQL-backed coordination (HA-capable default).
    Postgres,
    /// Single-node in-memory backend (rejected when `ha_mode: true`).
    InMemory,
    /// Valkey backend (requires `endpoint`).
    Valkey,
    /// Redis-compatible backend (requires `endpoint`).
    Redis,
    /// NATS backend (requires `endpoint`).
    Nats,
}

impl InfraBackendKind {
    /// Return the canonical snake_case backend identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::InMemory => "in_memory",
            Self::Valkey => "valkey",
            Self::Redis => "redis",
            Self::Nats => "nats",
        }
    }

    /// Returns `true` when this backend requires an explicit external `endpoint`.
    #[must_use]
    pub const fn requires_endpoint(self) -> bool {
        matches!(self, Self::Valkey | Self::Redis | Self::Nats)
    }
}

/// Backend specification for event bus, cache, presence store, or lease coordinator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InfraBackendSpec {
    /// Selected infrastructure backend implementation.
    pub backend: InfraBackendKind,
    /// External endpoint URI (required for `valkey`, `redis`, and `nats`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Optional `file:///...` secret reference for backend authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_file: Option<String>,
}

/// Client real-time transport mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientTransportBackend {
    /// WebSocket transport only.
    Websocket,
    /// Server-Sent Events transport only.
    Sse,
    /// Both WebSocket and Server-Sent Events transports.
    WebsocketAndSse,
}

/// Client push transport specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientTransportSpec {
    /// Transport mode (`websocket`, `sse`, or `websocket_and_sse`).
    pub backend: ClientTransportBackend,
    /// Optional heartbeat interval in seconds (5..=120).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heartbeat_seconds: Option<u32>,
}

/// Supported backends for the transactional outbox queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutboxQueueBackend {
    /// PostgreSQL transactional outbox.
    Postgres,
    /// NATS JetStream outbox (requires `endpoint`).
    Nats,
}

/// Transactional outbox queue specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutboxQueueSpec {
    /// Selected outbox backend (`postgres` or `nats`).
    pub backend: OutboxQueueBackend,
    /// External endpoint URI (required when `backend: nats`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Optional `file:///...` secret reference for authentication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_file: Option<String>,
}

/// Identity provider and RBAC specification matching `ServerConfig.identity`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct IdentitySpec {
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

/// Candidate ranking profile matching `ServerConfig.ranking_profiles.*`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct RankingProfileSpec {
    /// Restrict resolution to already-cached or immediately available items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_only: Option<bool>,
    /// Optional upper bound on candidate file size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_bytes: Option<u64>,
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

// ---------------------------------------------------------------------------
// 2. SuyoriPlugin
// ---------------------------------------------------------------------------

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
    /// Map of logical secret names to `file:///...` URIs.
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

// ---------------------------------------------------------------------------
// 3. SuyoriSmartView
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// 4. SuyoriShelfLayout
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// CRD Manifest Generation
// ---------------------------------------------------------------------------

/// Return all four generated `apiextensions.k8s.io/v1` `CustomResourceDefinition` objects.
#[must_use]
pub fn all_crds() -> Vec<CustomResourceDefinition> {
    vec![
        SuyoriInstance::crd(),
        SuyoriPlugin::crd(),
        SuyoriSmartView::crd(),
        SuyoriShelfLayout::crd(),
    ]
}

/// Render all four Kubernetes CRD manifests as a multi-document YAML stream.
pub fn render_crds_yaml() -> Result<String, OperatorError> {
    let crds = all_crds();
    let mut rendered = Vec::with_capacity(crds.len());
    for crd in &crds {
        rendered.push(serde_norway::to_string(crd)?);
    }
    Ok(rendered.join("---\n"))
}
