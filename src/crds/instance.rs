use std::collections::BTreeMap;
use std::fmt;

use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::media_relay::MediaRelaySpec;
use super::playback::{
    ClientVariantSpec, DeliveryPolicySpec, PolicyBindingSpec, RankingProfileSpec,
};
use super::policies::{IdentitySpec, LibrarySyncSpec, MetadataSpec};

/// Default container image for `suyori-core`.
pub const DEFAULT_CORE_IMAGE: &str = "ghcr.io/suyori-project/core@sha256:ae64a8067f898e8342f189e5a0971dc9006b778b1eec2a1ab9bcc1a4f8197f90";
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

fn default_postgres_dsn_key() -> String {
    "dsn".to_owned()
}

fn default_token_encryption_key() -> String {
    "token-kek".to_owned()
}

fn default_session_signing_key() -> String {
    "session-signing-key".to_owned()
}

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
    /// Core container resources in millicores and MiB.
    #[serde(default)]
    pub resources: CoreResources,
    /// Container image for `suyori-core`.
    #[serde(default = "default_image")]
    pub image: String,
    /// Enables high-availability fail-fast enforcement (rejects `in_memory` backends).
    #[serde(default)]
    pub ha_mode: bool,
    /// When true, `OpsService` and `/metrics` require an authenticated session with `ops_read`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ops_auth_required: Option<bool>,
    /// Optional hot-reload flag forwarded into `ServerConfig.server.hot_reload`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hot_reload: Option<bool>,
    /// Optional OpenTelemetry collector endpoint URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otel_endpoint: Option<String>,
    /// Explicitly allowed browser CORS origins for the Public API.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cors_allowed_origins: Vec<String>,
    /// Set `Secure` attribute on `HttpOnly` session cookies (Core defaults to `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie_secure: Option<bool>,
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
    /// Operator policy bindings keyed by profile UUID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profile_policy_overrides: BTreeMap<String, PolicyBindingSpec>,
    /// First-match client-specific policy narrowing variants.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub client_variants: Vec<ClientVariantSpec>,
    /// Optional playback progress percentage (1..=100) triggering next-episode prewarm hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub prewarm_threshold_percent: Option<u8>,
    /// Optional managed `suyori-media-relay` deployment, isolated control listener, and HPA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_relay: Option<MediaRelaySpec>,
}

/// CPU and memory allocation for a Core container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComputeSpec {
    /// Positive CPU allocation in millicores.
    pub cpu_millis: u32,
    /// Positive memory allocation in mebibytes.
    pub memory_mib: u32,
}

/// Kubernetes resource requests and limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoreResources {
    /// Scheduling requirements.
    pub requests: ComputeSpec,
    /// Runtime limits, at least as large as the corresponding requests.
    pub limits: ComputeSpec,
}

impl Default for CoreResources {
    fn default() -> Self {
        Self {
            requests: ComputeSpec {
                cpu_millis: 100,
                memory_mib: 128,
            },
            limits: ComputeSpec {
                cpu_millis: 1000,
                memory_mib: 512,
            },
        }
    }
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
    /// A same-name object belongs to another owner.
    OwnershipConflict,
    /// Compilation, JSON Schema validation, or HA topology checks failed.
    InvalidConfig,
}

impl fmt::Display for InstancePhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => f.write_str("Pending"),
            Self::Ready => f.write_str("Ready"),
            Self::Degraded => f.write_str("Degraded"),
            Self::OwnershipConflict => f.write_str("OwnershipConflict"),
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
    /// Instance generation evaluated by this status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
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
    /// Optional key mounted beside the DSN for its sslrootcert path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_key: Option<String>,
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
