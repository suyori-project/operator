//! Secret projections, bounds and workload probes.

use super::*;

#[test]
fn mounts_only_referenced_files_and_never_reads_secrets() {
    let mut instance = sample_ha_instance();
    let mut plugins = sample_plugins();
    let reference = "file:///run/secrets/oidc/additional";
    plugins[0]
        .spec
        .secret_files
        .insert("alt".into(), reference.into());
    let infra = &mut instance.spec.infrastructure;
    infra.event_bus.auth_file = Some(reference.into());
    infra.distributed_cache.auth_file = Some("file:///run/secrets/cache/key".into());
    infra.presence_store.auth_file = Some("file:///run/secrets/cache/key".into());
    infra.outbox_queue.auth_file = Some("file:///run/secrets/events/outbox".into());
    infra.lease_coordinator.auth_file = Some("file:///run/secrets/events/lease".into());
    instance
        .spec
        .identity
        .as_mut()
        .unwrap()
        .scim_bearer_token_file = Some("file:///run/secrets/oidc/scim".into());
    instance.spec.postgres_secret_ref.ca_key = Some("ca.crt".into());
    let compiled = compile_instance(&instance, &plugins, &[], &[], &[]).unwrap();
    let pod = compiled.deployment.spec.template.spec.unwrap();
    let container = &pod.containers[0];
    assert!(container.env.is_none() && container.env_from.is_none());
    let mounts = container.volume_mounts.as_ref().unwrap();
    assert_eq!(mounts.len(), 6);
    assert!(
        mounts
            .iter()
            .all(|m| m.read_only == Some(true) && m.sub_path.is_none())
    );
    let mut files = BTreeMap::new();
    for volume in pod.volumes.unwrap() {
        let Some(secret) = volume.secret else {
            continue;
        };
        assert_eq!(secret.default_mode, Some(0o440));
        assert_eq!(secret.optional, Some(false));
        let mount = mounts.iter().find(|m| m.name == volume.name).unwrap();
        let keys = secret
            .items
            .unwrap()
            .into_iter()
            .map(|f| {
                assert_eq!(f.key, f.path);
                f.key
            })
            .collect::<Vec<_>>();
        files.insert(mount.mount_path.clone(), keys);
    }
    assert_eq!(
        files["/run/secrets/oidc"],
        ["additional", "client-secret", "scim"]
    );
    assert_eq!(files["/run/secrets/postgres"], ["ca.crt", "dsn"]);
    assert_eq!(
        files["/run/secrets/security"],
        ["session-signing-key", "token-kek"]
    );
    assert_eq!(files["/run/secrets/cache"], ["key"]);
    assert_eq!(files["/run/secrets/events"], ["lease", "outbox"]);
    assert!(compiled.config_yaml.contains(reference));
}

#[test]
fn invalid_secret_uris_cannot_project_traversal_or_reserved_files() {
    for input in [
        "file:///etc/key",
        "file:///run/secrets/../key",
        "file:///run/secrets//key",
        "file:///run/secrets/a/b/key",
        "file:///run/secrets/oidc/%2e%2e",
        "file:///run/secrets/oidc/..data",
        "file:///run/secrets/postgres/key",
        "file:///run/secrets/security/key",
        "file:///run/secrets/suyori-prod-postgres/key",
        "file:///run/secrets/a/key?query",
        "file:///run/secrets/-name/key",
        "/run/secrets/a/missing",
    ] {
        let mut instance = sample_ha_instance();
        instance.spec.infrastructure.distributed_cache.auth_file = Some(input.into());
        assert!(compile_instance(&instance, &[], &[], &[], &[]).is_err());
        let mut plugins = sample_plugins();
        plugins[0]
            .spec
            .secret_files
            .insert("secret".into(), input.into());
        assert!(compile_instance(&sample_ha_instance(), &plugins, &[], &[], &[]).is_err());
    }
}

#[test]
fn excluded_plugins_do_not_add_mounts_or_change_the_payload() {
    let instance = sample_ha_instance();
    let mut plugins = sample_plugins();
    for plugin in &mut plugins {
        plugin.metadata.namespace = Some("other".into());
    }
    let empty = compile_instance(&instance, &[], &[], &[], &[]).unwrap();
    let ignored = compile_instance(&instance, &plugins, &[], &[], &[]).unwrap();
    assert_eq!(ignored.config_sha256, empty.config_sha256);
    assert_eq!(ignored.deployment, empty.deployment);
}

#[test]
fn configurable_limits_and_named_port_probes_are_enforced() {
    let mut instance = sample_ha_instance();
    instance.spec.resources.requests.cpu_millis = 250;
    instance.spec.resources.limits.memory_mib = 768;
    instance.spec.public_port = 8181;
    let compiled = compile_instance(&instance, &[], &[], &[], &[]).unwrap();
    let pod = compiled.deployment.spec.template.spec.unwrap();
    let container = &pod.containers[0];
    let resources = container.resources.as_ref().unwrap();
    assert_eq!(resources.requests.as_ref().unwrap()["cpu"].0, "250m");
    assert_eq!(resources.limits.as_ref().unwrap()["memory"].0, "768Mi");
    for (probe, path) in [
        (&container.startup_probe, "/healthz"),
        (&container.liveness_probe, "/healthz"),
        (&container.readiness_probe, "/readyz"),
    ] {
        let http = probe.as_ref().unwrap().http_get.as_ref().unwrap();
        assert_eq!(http.path.as_deref(), Some(path));
        assert_eq!(http.port, IntOrString::String("public".to_owned()));
    }
    instance.spec.resources.limits.cpu_millis = 249;
    assert!(compile_instance(&instance, &[], &[], &[], &[]).is_err());
}
