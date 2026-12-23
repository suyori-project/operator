use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::instance::CoreResources;

/// Default container port for the stateless `suyori-media-relay` HTTP `/media/` listener.
pub const DEFAULT_MEDIA_RELAY_PORT: u16 = 8082;
/// Default isolated Core port serving `suyori.relay.v1.RelayControlService`.
pub const DEFAULT_MEDIA_RELAY_CONTROL_PORT: u16 = 9091;

const fn default_relay_replicas() -> i32 {
    1
}

const fn default_relay_port() -> u16 {
    DEFAULT_MEDIA_RELAY_PORT
}

const fn default_relay_control_port() -> u16 {
    DEFAULT_MEDIA_RELAY_CONTROL_PORT
}

fn default_ticket_signing_key() -> String {
    "ticket-signing-key".to_owned()
}

/// Declarative configuration for a managed `suyori-media-relay` deployment,
/// its isolated `RelayControlService` listener on Core, and optional HPA scaling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaRelaySpec {
    /// Container image for `suyori-media-relay` (prefer a digest-pinned image reference).
    pub image: String,
    /// Desired `media-relay` pod replicas when `autoscaling` is omitted.
    #[serde(default = "default_relay_replicas")]
    pub replicas: i32,
    /// Container CPU and memory requests and limits for `media-relay`.
    #[serde(default)]
    pub resources: CoreResources,
    /// HTTP listener port exposed by `media-relay` for `/media/`, probes, and metrics (defaults to `8082`).
    #[serde(default = "default_relay_port")]
    pub port: u16,
    /// Isolated internal listener port on Core serving `RelayControlService` (defaults to `9091`).
    #[serde(default = "default_relay_control_port")]
    pub control_port: u16,
    /// Public HTTP(S) base URL or root-relative path prefix (for example `/media` or `https://media.example.org/media`).
    pub public_base_url: String,
    /// Optional internal HTTP(S) base URL for server-side consumers such as transform workers.
    /// Defaults to `http://suyori-<instance>-media-relay:<port>/media`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_base_url: Option<String>,
    /// Optional internal ConnectRPC endpoint used by `media-relay` to call Core's `RelayControlService`.
    /// Defaults to `http://suyori-<instance>-relay-control:<control_port>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_endpoint: Option<String>,
    /// Kubernetes Secret providing the shared ticket signing key and optional control auth token.
    pub ticket_signing_secret_ref: MediaRelaySecretRef,
    /// Lifetime in seconds for opaque signed `/media/` tickets (`5..=86400`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 5, max = 86400))]
    pub ticket_ttl_seconds: Option<u32>,
    /// Active cross-replica revocation stream heartbeat, replay, and fail-closed settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation: Option<MediaRelayRevocationSpec>,
    /// Optional maximum concurrent streams enforced per `media-relay` replica.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_concurrent_streams: Option<u32>,
    /// Optional `autoscaling/v2` `HorizontalPodAutoscaler` targeting the `media-relay` Deployment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autoscaling: Option<MediaRelayAutoscalingSpec>,
}

/// Reference to a Kubernetes Secret mounted read-only at `/run/secrets/media-relay`
/// in both Core and `media-relay` containers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaRelaySecretRef {
    /// Kubernetes Secret name. Must be distinct from the PostgreSQL and security Secrets.
    pub name: String,
    /// Secret key holding the shared ticket signing key (defaults to `ticket-signing-key`).
    #[serde(default = "default_ticket_signing_key")]
    pub ticket_signing_key: String,
    /// Optional Secret key holding the bearer token authenticating `media-relay` requests to Core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_auth_token_key: Option<String>,
}

/// Active revocation settings matching `ServerConfig.media_relay.revocation`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct MediaRelayRevocationSpec {
    /// Interval in seconds between `WatchRevocations` liveness heartbeats emitted by Core (`1..=300`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 300))]
    pub heartbeat_seconds: Option<u32>,
    /// Maximum seconds without a heartbeat before `media-relay` treats cached grants as stale (`5..=3600`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 5, max = 3600))]
    pub staleness_window_seconds: Option<u32>,
    /// Recent revocation events retained by Core for reconnecting replicas (`64..=100000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 64, max = 100000))]
    pub replay_buffer_size: Option<u32>,
    /// Reject cached grants once `staleness_window_seconds` elapses without a live stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_closed: Option<bool>,
}

/// Optional `HorizontalPodAutoscaler` configuration for `media-relay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaRelayAutoscalingSpec {
    /// Minimum number of `media-relay` replicas (`>= 1`).
    #[schemars(range(min = 1))]
    pub min_replicas: i32,
    /// Maximum number of `media-relay` replicas (`>= min_replicas`).
    #[schemars(range(min = 1))]
    pub max_replicas: i32,
    /// Target average CPU utilization percentage (`1..=100`). Defaults to `75` when neither target is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub target_cpu_utilization_percentage: Option<i32>,
    /// Optional target average memory utilization percentage (`1..=100`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub target_memory_utilization_percentage: Option<i32>,
}
