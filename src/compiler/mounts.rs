//! Translate canonical file URIs to projected keys. The controller never reads Secrets.

use super::validation::{validate_secret_key, validate_secret_name};
use super::{
    CONFIG_MOUNT_PATH, MEDIA_RELAY_SECRET_MOUNT_PATH, POSTGRES_SECRET_MOUNT_PATH,
    SECURITY_SECRET_MOUNT_PATH,
};
use crate::crds::MediaRelaySpec;
use crate::{OperatorError, SuyoriInstance, SuyoriPlugin};
use k8s_openapi::api::core::v1::{
    ConfigMapVolumeSource, KeyToPath, SecretVolumeSource, Volume, VolumeMount,
};
use std::collections::{BTreeMap, BTreeSet};

fn files<'a>(
    instance: &'a SuyoriInstance,
    plugins: &[&'a SuyoriPlugin],
) -> Result<BTreeMap<&'a str, BTreeSet<&'a str>>, OperatorError> {
    let spec = &instance.spec;
    let infra = &spec.infrastructure;
    let credentials = [
        infra.event_bus.auth_file.as_ref(),
        infra.distributed_cache.auth_file.as_ref(),
        infra.presence_store.auth_file.as_ref(),
        infra.outbox_queue.auth_file.as_ref(),
        infra.lease_coordinator.auth_file.as_ref(),
        spec.identity
            .as_ref()
            .and_then(|s| s.scim_bearer_token_file.as_ref()),
    ];
    let mut refs = BTreeMap::<_, BTreeSet<_>>::new();
    for uri in credentials
        .into_iter()
        .flatten()
        .chain(plugins.iter().flat_map(|s| s.spec.secret_files.values()))
    {
        let (name, key) = uri
            .strip_prefix("file:///run/secrets/")
            .and_then(|p| p.split_once('/'))
            .ok_or_else(|| {
                OperatorError::InvalidInstance("use file:///run/secrets/<secret-name>/<key>".into())
            })?;
        validate_secret_name(name, "secret file directory")?;
        validate_secret_key(key, "secret file")?;
        if matches!(name, "postgres" | "security" | "media-relay")
            || name == spec.postgres_secret_ref.name
            || name == spec.security_secret_ref.name
            || spec
                .media_relay
                .as_ref()
                .is_some_and(|relay| name == relay.ticket_signing_secret_ref.name)
        {
            return Err(OperatorError::InvalidInstance(
                "the PostgreSQL, security, and media-relay Secrets are reserved".into(),
            ));
        }
        refs.entry(name).or_default().insert(key);
    }
    Ok(refs)
}

fn mount(name: &str, path: &str) -> VolumeMount {
    VolumeMount {
        name: name.into(),
        mount_path: path.into(),
        read_only: Some(true),
        ..Default::default()
    }
}

pub(super) fn volumes(
    instance: &SuyoriInstance,
    instance_name: &str,
    plugins: &[&SuyoriPlugin],
) -> Result<(Vec<Volume>, Vec<VolumeMount>), OperatorError> {
    let mut volumes = vec![Volume {
        name: "config".into(),
        config_map: Some(ConfigMapVolumeSource {
            name: format!("suyori-{instance_name}-config"),
            ..Default::default()
        }),
        ..Default::default()
    }];
    let mut mounts = vec![mount("config", CONFIG_MOUNT_PATH)];
    let mut include = |id: &str, path: &str, name: &str, keys: BTreeSet<&str>| {
        let items = keys
            .into_iter()
            .map(|key| KeyToPath {
                key: key.into(),
                path: key.into(),
                ..Default::default()
            })
            .collect();
        volumes.push(Volume {
            name: id.into(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(name.into()),
                default_mode: Some(0o440),
                items: Some(items),
                optional: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        });
        mounts.push(mount(id, path));
    };
    let pg = &instance.spec.postgres_secret_ref;
    let mut pg_keys = BTreeSet::from([pg.dsn_key.as_str()]);
    if let Some(ca) = &pg.ca_key
        && !pg_keys.insert(ca.as_str())
    {
        return Err(OperatorError::InvalidInstance(
            "PostgreSQL CA and DSN must be distinct keys".into(),
        ));
    }
    include(
        "postgres-secret",
        POSTGRES_SECRET_MOUNT_PATH,
        &pg.name,
        pg_keys,
    );
    let security = &instance.spec.security_secret_ref;
    include(
        "security-secret",
        SECURITY_SECRET_MOUNT_PATH,
        &security.name,
        BTreeSet::from([
            security.token_encryption_key.as_str(),
            security.session_signing_key.as_str(),
        ]),
    );
    if let Some(ref relay) = instance.spec.media_relay {
        let secret_ref = &relay.ticket_signing_secret_ref;
        let mut keys = BTreeSet::from([secret_ref.ticket_signing_key.as_str()]);
        if let Some(ref auth_key) = secret_ref.control_auth_token_key {
            keys.insert(auth_key.as_str());
        }
        include(
            "media-relay-secret",
            MEDIA_RELAY_SECRET_MOUNT_PATH,
            &secret_ref.name,
            keys,
        );
    }
    for (i, (name, keys)) in files(instance, plugins)?.into_iter().enumerate() {
        include(
            &format!("extra-secret-{i}"),
            &format!("/run/secrets/{name}"),
            name,
            keys,
        );
    }
    Ok((volumes, mounts))
}

fn media_relay_secret_volume(relay: &MediaRelaySpec) -> (Volume, VolumeMount) {
    let secret_ref = &relay.ticket_signing_secret_ref;
    let mut keys = BTreeSet::from([secret_ref.ticket_signing_key.as_str()]);
    if let Some(ref auth_key) = secret_ref.control_auth_token_key {
        keys.insert(auth_key.as_str());
    }
    let items = keys
        .into_iter()
        .map(|key| KeyToPath {
            key: key.into(),
            path: key.into(),
            ..Default::default()
        })
        .collect();
    let volume = Volume {
        name: "media-relay-secret".into(),
        secret: Some(SecretVolumeSource {
            secret_name: Some(secret_ref.name.clone()),
            default_mode: Some(0o440),
            items: Some(items),
            optional: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let volume_mount = mount("media-relay-secret", MEDIA_RELAY_SECRET_MOUNT_PATH);
    (volume, volume_mount)
}

pub(super) fn media_relay_volumes(relay: &MediaRelaySpec) -> (Vec<Volume>, Vec<VolumeMount>) {
    let (volume, volume_mount) = media_relay_secret_volume(relay);
    (vec![volume], vec![volume_mount])
}
