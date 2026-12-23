//! Nonroot Core pod with read-only configuration and explicit resource and startup checks.

use super::{
    CONFIG_MOUNT_PATH, CONFIG_SHA256_ANNOTATION, DISTROLESS_NONROOT_UID, build_object_meta,
    common_labels, core_selector_labels, mounts,
};
use crate::OperatorError;
use crate::crds::{ComputeSpec, SuyoriInstance, SuyoriPlugin};
use k8s_openapi::api::apps::v1::{Deployment, DeploymentSpec};
use k8s_openapi::api::core::v1::{
    Capabilities, Container, ContainerPort, HTTPGetAction, PodSecurityContext, PodSpec,
    PodTemplateSpec, Probe, ResourceRequirements, SeccompProfile, SecurityContext,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::{api::resource::Quantity, util::intstr::IntOrString};
use std::collections::BTreeMap;

pub(super) fn amounts(spec: &ComputeSpec) -> BTreeMap<String, Quantity> {
    BTreeMap::from([
        ("cpu".to_owned(), Quantity(format!("{}m", spec.cpu_millis))),
        (
            "memory".to_owned(),
            Quantity(format!("{}Mi", spec.memory_mib)),
        ),
    ])
}

fn probe(path: &str, period: i32, failures: i32) -> Probe {
    Probe {
        http_get: Some(HTTPGetAction {
            port: IntOrString::String("public".into()),
            path: Some(path.into()),
            ..Default::default()
        }),
        timeout_seconds: Some(3),
        period_seconds: Some(period),
        failure_threshold: Some(failures),
        ..Default::default()
    }
}

pub(super) fn build_deployment(
    instance: &SuyoriInstance,
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    config_sha256: &str,
    plugins: &[&SuyoriPlugin],
) -> Result<Deployment, OperatorError> {
    let (volumes, mounts) = mounts::volumes(instance, instance_name, plugins)?;
    let pod_labels = common_labels(instance_name, "core");
    let selector_labels = core_selector_labels(instance_name);
    let pod_annotations = BTreeMap::from([(
        CONFIG_SHA256_ANNOTATION.to_owned(),
        config_sha256.to_owned(),
    )]);

    let mut ports = vec![
        ContainerPort {
            name: Some("public".to_owned()),
            container_port: i32::from(instance.spec.public_port),
            protocol: Some("TCP".to_owned()),
            ..ContainerPort::default()
        },
        ContainerPort {
            name: Some("ops".to_owned()),
            container_port: i32::from(instance.spec.ops_port),
            protocol: Some("TCP".to_owned()),
            ..ContainerPort::default()
        },
    ];
    if let Some(ref relay) = instance.spec.media_relay {
        ports.push(ContainerPort {
            name: Some("relay-control".to_owned()),
            container_port: i32::from(relay.control_port),
            protocol: Some("TCP".to_owned()),
            ..ContainerPort::default()
        });
    }

    let container = Container {
        name: "core".to_owned(),
        image: Some(instance.spec.image.clone()),
        args: Some(vec![
            "--config".to_owned(),
            format!("{CONFIG_MOUNT_PATH}/config.yaml"),
        ]),
        ports: Some(ports),
        security_context: Some(SecurityContext {
            allow_privilege_escalation: Some(false),
            capabilities: Some(Capabilities {
                drop: Some(vec!["ALL".to_owned()]),
                ..Capabilities::default()
            }),
            read_only_root_filesystem: Some(true),
            run_as_group: Some(DISTROLESS_NONROOT_UID),
            run_as_non_root: Some(true),
            run_as_user: Some(DISTROLESS_NONROOT_UID),
            ..SecurityContext::default()
        }),
        volume_mounts: Some(mounts),
        resources: Some(ResourceRequirements {
            requests: Some(amounts(&instance.spec.resources.requests)),
            limits: Some(amounts(&instance.spec.resources.limits)),
            ..Default::default()
        }),
        startup_probe: Some(probe("/healthz", 3, 60)),
        liveness_probe: Some(probe("/healthz", 10, 3)),
        readiness_probe: Some(probe("/readyz", 5, 3)),
        ..Container::default()
    };
    Ok(Deployment {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-core"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: DeploymentSpec {
            replicas: Some(instance.spec.replicas),
            selector: LabelSelector {
                match_labels: Some(selector_labels),
                ..LabelSelector::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(pod_labels),
                    annotations: Some(pod_annotations),
                    ..ObjectMeta::default()
                }),
                spec: Some(PodSpec {
                    automount_service_account_token: Some(false),
                    security_context: Some(PodSecurityContext {
                        fs_group: Some(DISTROLESS_NONROOT_UID),
                        run_as_group: Some(DISTROLESS_NONROOT_UID),
                        run_as_non_root: Some(true),
                        run_as_user: Some(DISTROLESS_NONROOT_UID),
                        seccomp_profile: Some(SeccompProfile {
                            type_: "RuntimeDefault".to_owned(),
                            ..SeccompProfile::default()
                        }),
                        ..PodSecurityContext::default()
                    }),
                    containers: vec![container],
                    volumes: Some(volumes),
                    ..PodSpec::default()
                }),
            },
            ..DeploymentSpec::default()
        },
        ..Deployment::default()
    })
}
