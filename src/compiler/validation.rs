//! Reject invalid resource names and ambiguous file references before applying a workload.

use crate::crds::MediaRelaySpec;
use crate::{OperatorError, SuyoriInstance};

pub(super) fn validate_instance_basics(instance: &SuyoriInstance) -> Result<&str, OperatorError> {
    let name = instance
        .metadata
        .name
        .as_deref()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| {
            OperatorError::InvalidInstance("metadata.name must be non-empty".to_owned())
        })?;

    if name.len() > 42 || !dns_label(name) {
        return Err(OperatorError::InvalidInstance(
            "metadata.name must be a DNS label of at most 42 characters".to_owned(),
        ));
    }

    if instance.spec.replicas < 0 {
        return Err(OperatorError::InvalidReplicas(instance.spec.replicas));
    }

    if instance.spec.public_port == 0
        || instance.spec.ops_port == 0
        || instance.spec.public_port == instance.spec.ops_port
    {
        return Err(OperatorError::InvalidPorts {
            public_port: instance.spec.public_port,
            ops_port: instance.spec.ops_port,
        });
    }

    if instance.spec.image.trim().is_empty() {
        return Err(OperatorError::InvalidInstance(
            "spec.image must be non-empty".to_owned(),
        ));
    }

    validate_secret_name(
        &instance.spec.postgres_secret_ref.name,
        "spec.postgres_secret_ref.name",
    )?;
    validate_secret_key(
        &instance.spec.postgres_secret_ref.dsn_key,
        "spec.postgres_secret_ref.dsn_key",
    )?;
    validate_secret_name(
        &instance.spec.security_secret_ref.name,
        "spec.security_secret_ref.name",
    )?;
    validate_secret_key(
        &instance.spec.security_secret_ref.token_encryption_key,
        "spec.security_secret_ref.token_encryption_key",
    )?;
    validate_secret_key(
        &instance.spec.security_secret_ref.session_signing_key,
        "spec.security_secret_ref.session_signing_key",
    )?;

    if let Some(key) = &instance.spec.postgres_secret_ref.ca_key {
        validate_secret_key(key, "spec.postgres_secret_ref.ca_key")?;
    }
    let security = &instance.spec.security_secret_ref;
    if security.session_signing_key == security.token_encryption_key {
        return Err(OperatorError::InvalidInstance(
            "security keys must be distinct".into(),
        ));
    }
    let resources = &instance.spec.resources;
    if resources.requests.cpu_millis == 0
        || resources.requests.memory_mib == 0
        || resources.requests.cpu_millis > resources.limits.cpu_millis
        || resources.requests.memory_mib > resources.limits.memory_mib
    {
        return Err(OperatorError::InvalidInstance(
            "CPU and memory requests must be positive and within limits".into(),
        ));
    }
    if let Some(ref relay) = instance.spec.media_relay {
        validate_media_relay(instance, relay)?;
    }
    Ok(name)
}

fn validate_media_relay(
    instance: &SuyoriInstance,
    relay: &MediaRelaySpec,
) -> Result<(), OperatorError> {
    if relay.image.trim().is_empty() {
        return Err(OperatorError::InvalidInstance(
            "spec.media_relay.image must be non-empty".into(),
        ));
    }
    if relay.replicas < 0 {
        return Err(OperatorError::InvalidReplicas(relay.replicas));
    }
    if relay.port == 0 {
        return Err(OperatorError::InvalidInstance(
            "spec.media_relay.port must be non-zero".into(),
        ));
    }
    if relay.control_port == 0
        || relay.control_port == instance.spec.public_port
        || relay.control_port == instance.spec.ops_port
    {
        return Err(OperatorError::InvalidInstance(
            "spec.media_relay.control_port must be non-zero and distinct from public_port and ops_port"
                .into(),
        ));
    }
    let resources = &relay.resources;
    if resources.requests.cpu_millis == 0
        || resources.requests.memory_mib == 0
        || resources.requests.cpu_millis > resources.limits.cpu_millis
        || resources.requests.memory_mib > resources.limits.memory_mib
    {
        return Err(OperatorError::InvalidInstance(
            "media-relay CPU and memory requests must be positive and within limits".into(),
        ));
    }
    let secret_ref = &relay.ticket_signing_secret_ref;
    validate_secret_name(
        &secret_ref.name,
        "spec.media_relay.ticket_signing_secret_ref.name",
    )?;
    if secret_ref.name == instance.spec.postgres_secret_ref.name
        || secret_ref.name == instance.spec.security_secret_ref.name
    {
        return Err(OperatorError::InvalidInstance(
            "the media-relay Secret must be distinct from the PostgreSQL and security Secrets"
                .into(),
        ));
    }
    validate_secret_key(
        &secret_ref.ticket_signing_key,
        "spec.media_relay.ticket_signing_secret_ref.ticket_signing_key",
    )?;
    if let Some(ref auth_key) = secret_ref.control_auth_token_key {
        validate_secret_key(
            auth_key,
            "spec.media_relay.ticket_signing_secret_ref.control_auth_token_key",
        )?;
        if auth_key == &secret_ref.ticket_signing_key {
            return Err(OperatorError::InvalidInstance(
                "media-relay ticket signing and control auth keys must be distinct".into(),
            ));
        }
    }
    if let Some(ref hpa) = relay.autoscaling {
        if hpa.min_replicas < 1 || hpa.max_replicas < hpa.min_replicas {
            return Err(OperatorError::InvalidInstance(
                "media-relay autoscaling requires 1 <= min_replicas <= max_replicas".into(),
            ));
        }
        for (target, label) in [
            (
                hpa.target_cpu_utilization_percentage,
                "target_cpu_utilization_percentage",
            ),
            (
                hpa.target_memory_utilization_percentage,
                "target_memory_utilization_percentage",
            ),
        ] {
            if let Some(pct) = target
                && !(1..=100).contains(&pct)
            {
                return Err(OperatorError::InvalidInstance(format!(
                    "media-relay autoscaling {label} must be between 1 and 100"
                )));
            }
        }
    }
    Ok(())
}

fn dns_label(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn validate_secret_name(name: &str, field: &str) -> Result<(), OperatorError> {
    if name.len() > 253 || !name.split('.').all(dns_label) {
        return Err(OperatorError::InvalidInstance(format!(
            "{field} must be a Kubernetes Secret name"
        )));
    }
    Ok(())
}

pub(super) fn validate_secret_key(key: &str, field: &str) -> Result<(), OperatorError> {
    if key.is_empty()
        || key.len() > 253
        || key == "."
        || key.starts_with("..")
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
    {
        return Err(OperatorError::InvalidInstance(format!(
            "{field} must be a single Secret key"
        )));
    }
    Ok(())
}
