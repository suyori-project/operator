//! Typed error definitions for the Suyori Kubernetes operator.

use thiserror::Error;

/// Errors returned while validating, compiling, rendering, or reconciling Suyori resources.
#[derive(Debug, Error)]
pub enum OperatorError {
    /// Invalid or incomplete Kubernetes resource metadata or basic instance configuration.
    #[error("invalid SuyoriInstance configuration: {0}")]
    InvalidInstance(String),

    /// Invalid or colliding public/ops listener ports.
    #[error(
        "invalid port configuration: public_port={public_port}, ops_port={ops_port} (ports must be non-zero and distinct)"
    )]
    InvalidPorts {
        /// Configured public API port.
        public_port: u16,
        /// Configured isolated ops port.
        ops_port: u16,
    },

    /// Negative replica count requested.
    #[error("invalid replica count {0}: replicas must be >= 0")]
    InvalidReplicas(i32),

    /// Failed compiling an embedded Draft 2020-12 JSON Schema.
    #[error("failed compiling embedded schema `{schema}`: {message}")]
    SchemaCompile {
        /// Embedded schema file name.
        schema: &'static str,
        /// Underlying compilation message.
        message: String,
    },

    /// Compiled declarative YAML document violated its canonical Suyori v1 JSON Schema.
    #[error("schema validation failed for `{document}`:\n{}", format_errors(.errors))]
    SchemaValidationFailed {
        /// Logical document name (for example `config.yaml`).
        document: &'static str,
        /// Sorted list of schema violation messages.
        errors: Vec<String>,
    },

    /// High-availability topology or semantic invariant failed.
    #[error("HA/topology validation failed:\n{}", format_errors(.violations))]
    HaTopologyViolation {
        /// Sorted list of HA or semantic violations.
        violations: Vec<String>,
    },

    /// YAML serialization or deserialization failed.
    #[error("YAML processing failed: {0}")]
    Yaml(#[from] serde_norway::Error),

    /// JSON serialization or deserialization failed.
    #[error("JSON processing failed: {0}")]
    Json(#[from] serde_json::Error),

    /// A same-name object exists outside this instance's control.
    #[error("resource ownership conflict")]
    OwnershipConflict,

    /// Object identity or resourceVersion is missing or changed.
    #[error("resource identity is unavailable")]
    MissingIdentity,

    /// The controller or management listener exited unexpectedly.
    #[error("operator runtime stopped unexpectedly")]
    Runtime,

    /// Kubernetes API client error during reconciliation.
    #[error("Kubernetes API error: {0}")]
    Kube(#[from] kube::Error),
}

fn format_errors(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("  - {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}
