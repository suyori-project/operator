//! Hardened `media-relay` Deployment, Services, NetworkPolicy, and optional HPA.

use super::deployment::amounts;
use super::{
    CONFIG_SHA256_ANNOTATION, DISTROLESS_NONROOT_UID, MEDIA_RELAY_SECRET_MOUNT_PATH,
    build_object_meta, common_labels_for, core_selector_labels, media_relay_selector_labels,
    mounts,
};
use crate::OperatorError;
use crate::crds::{MediaRelayAutoscalingSpec, MediaRelaySpec};
use k8s_openapi::api::{
    apps::v1::{Deployment, DeploymentSpec},
    autoscaling::v2::{
        CrossVersionObjectReference, HorizontalPodAutoscaler, HorizontalPodAutoscalerSpec,
        MetricSpec, MetricTarget, ResourceMetricSource,
    },
    core::v1::{
        Capabilities, Container, ContainerPort, EnvVar, HTTPGetAction, PodSecurityContext, PodSpec,
        PodTemplateSpec, Probe, ResourceRequirements, SeccompProfile, SecurityContext, Service,
        ServicePort, ServiceSpec,
    },
    networking::v1::{
        NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicyPort, NetworkPolicySpec,
    },
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use std::collections::BTreeMap;

/// Default average CPU utilization target when `autoscaling` omits explicit metric targets.
const DEFAULT_HPA_CPU_UTILIZATION: i32 = 75;

/// Managed Kubernetes resources supporting a `media-relay` deployment for one instance.
#[derive(Debug, Clone)]
pub struct CompiledMediaRelayResources {
    /// Internal `Service` exposing Core's isolated `RelayControlService` listener.
    pub control_service: Service,
    /// ClusterIP `Service` exposing `media-relay`'s `/media/` HTTP listener.
    pub service: Service,
    /// Hardened nonroot distroless `Deployment` running stateless `media-relay` replicas.
    pub deployment: Deployment,
    /// Ingress `NetworkPolicy` admitting TCP traffic on `media-relay`'s HTTP port.
    pub network_policy: NetworkPolicy,
    /// Optional `autoscaling/v2` `HorizontalPodAutoscaler` when `media_relay.autoscaling` is set.
    pub hpa: Option<HorizontalPodAutoscaler>,
}

pub(super) fn default_relay_internal_base_url(instance_name: &str, port: u16) -> String {
    format!("http://suyori-{instance_name}-media-relay:{port}/media")
}

pub(super) fn default_relay_control_endpoint(instance_name: &str, control_port: u16) -> String {
    format!("http://suyori-{instance_name}-relay-control:{control_port}")
}

pub(super) fn build_media_relay_resources(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    config_sha256: &str,
    relay: &MediaRelaySpec,
) -> Result<CompiledMediaRelayResources, OperatorError> {
    let control_service =
        build_relay_control_service(instance_name, namespace, owner_refs, relay.control_port);
    let service = build_relay_service(instance_name, namespace, owner_refs, relay.port);
    let deployment =
        build_relay_deployment(instance_name, namespace, owner_refs, config_sha256, relay)?;
    let network_policy = build_relay_network_policy(instance_name, namespace, owner_refs);
    let hpa = relay
        .autoscaling
        .as_ref()
        .map(|autoscaling| build_relay_hpa(instance_name, namespace, owner_refs, autoscaling));

    Ok(CompiledMediaRelayResources {
        control_service,
        service,
        deployment,
        network_policy,
        hpa,
    })
}

fn relay_probe(path: &str, period: i32, failures: i32) -> Probe {
    Probe {
        http_get: Some(HTTPGetAction {
            port: IntOrString::String("http".into()),
            path: Some(path.into()),
            ..Default::default()
        }),
        timeout_seconds: Some(3),
        period_seconds: Some(period),
        failure_threshold: Some(failures),
        ..Default::default()
    }
}

fn relay_env(instance_name: &str, relay: &MediaRelaySpec) -> Vec<EnvVar> {
    let control_endpoint = relay
        .control_endpoint
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| default_relay_control_endpoint(instance_name, relay.control_port));
    let mut env = vec![
        EnvVar {
            name: "SUYORI_MEDIA_RELAY_LISTEN".to_owned(),
            value: Some(format!("0.0.0.0:{}", relay.port)),
            ..EnvVar::default()
        },
        EnvVar {
            name: "SUYORI_MEDIA_RELAY_CONTROL_ENDPOINT".to_owned(),
            value: Some(control_endpoint),
            ..EnvVar::default()
        },
        EnvVar {
            name: "SUYORI_MEDIA_RELAY_TICKET_SIGNING_KEY_FILE".to_owned(),
            value: Some(format!(
                "file://{MEDIA_RELAY_SECRET_MOUNT_PATH}/{}",
                relay.ticket_signing_secret_ref.ticket_signing_key
            )),
            ..EnvVar::default()
        },
    ];
    if let Some(ref key) = relay.ticket_signing_secret_ref.control_auth_token_key {
        env.push(EnvVar {
            name: "SUYORI_MEDIA_RELAY_CONTROL_AUTH_TOKEN_FILE".to_owned(),
            value: Some(format!("file://{MEDIA_RELAY_SECRET_MOUNT_PATH}/{key}")),
            ..EnvVar::default()
        });
    }
    if let Some(max_streams) = relay.max_concurrent_streams {
        env.push(EnvVar {
            name: "SUYORI_MEDIA_RELAY_MAX_CONCURRENT_STREAMS".to_owned(),
            value: Some(max_streams.to_string()),
            ..EnvVar::default()
        });
    }
    if let Some(ref revocation) = relay.revocation {
        if let Some(window) = revocation.staleness_window_seconds {
            env.push(EnvVar {
                name: "SUYORI_MEDIA_RELAY_REVOCATION_STALENESS_SECS".to_owned(),
                value: Some(window.to_string()),
                ..EnvVar::default()
            });
        }
        if let Some(fail_closed) = revocation.fail_closed {
            env.push(EnvVar {
                name: "SUYORI_MEDIA_RELAY_REVOCATION_FAIL_CLOSED".to_owned(),
                value: Some(fail_closed.to_string()),
                ..EnvVar::default()
            });
        }
    }
    env
}

fn build_relay_deployment(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    config_sha256: &str,
    relay: &MediaRelaySpec,
) -> Result<Deployment, OperatorError> {
    let (volumes, volume_mounts) = mounts::media_relay_volumes(relay);
    let labels = common_labels_for(instance_name, "media-relay", "suyori-media-relay");
    let selector_labels = media_relay_selector_labels(instance_name);
    let pod_annotations = BTreeMap::from([(
        CONFIG_SHA256_ANNOTATION.to_owned(),
        config_sha256.to_owned(),
    )]);

    let container = Container {
        name: "media-relay".to_owned(),
        image: Some(relay.image.clone()),
        env: Some(relay_env(instance_name, relay)),
        ports: Some(vec![ContainerPort {
            name: Some("http".to_owned()),
            container_port: i32::from(relay.port),
            protocol: Some("TCP".to_owned()),
            ..ContainerPort::default()
        }]),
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
        volume_mounts: Some(volume_mounts),
        resources: Some(ResourceRequirements {
            requests: Some(amounts(&relay.resources.requests)),
            limits: Some(amounts(&relay.resources.limits)),
            ..Default::default()
        }),
        startup_probe: Some(relay_probe("/healthz", 3, 30)),
        liveness_probe: Some(relay_probe("/healthz", 10, 3)),
        readiness_probe: Some(relay_probe("/readyz", 5, 3)),
        ..Container::default()
    };

    // Omit spec.replicas when HPA manages scaling so Server-Side Apply does not fight it.
    let replicas = if relay.autoscaling.is_some() {
        None
    } else {
        Some(relay.replicas)
    };

    Ok(Deployment {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-media-relay"),
            namespace,
            labels.clone(),
            None,
            owner_refs,
        ),
        spec: DeploymentSpec {
            replicas,
            selector: LabelSelector {
                match_labels: Some(selector_labels),
                ..LabelSelector::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels),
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

fn build_relay_control_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    control_port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-relay-control"),
            namespace,
            common_labels_for(instance_name, "core-relay-control", "suyori-core"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(core_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("relay-control".to_owned()),
                port: i32::from(control_port),
                target_port: Some(IntOrString::String("relay-control".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

fn build_relay_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-media-relay"),
            namespace,
            common_labels_for(instance_name, "media-relay", "suyori-media-relay"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(media_relay_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("http".to_owned()),
                port: i32::from(port),
                target_port: Some(IntOrString::String("http".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

fn build_relay_network_policy(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
) -> NetworkPolicy {
    NetworkPolicy {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-media-relay-ingress"),
            namespace,
            common_labels_for(instance_name, "media-relay", "suyori-media-relay"),
            None,
            owner_refs,
        ),
        spec: Some(NetworkPolicySpec {
            pod_selector: Some(LabelSelector {
                match_labels: Some(media_relay_selector_labels(instance_name)),
                ..LabelSelector::default()
            }),
            policy_types: Some(vec!["Ingress".to_owned()]),
            ingress: Some(vec![NetworkPolicyIngressRule {
                ports: Some(vec![NetworkPolicyPort {
                    protocol: Some("TCP".to_owned()),
                    port: Some(IntOrString::String("http".into())),
                    ..NetworkPolicyPort::default()
                }]),
                from: None,
            }]),
            ..NetworkPolicySpec::default()
        }),
    }
}

fn build_relay_hpa(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    autoscaling: &MediaRelayAutoscalingSpec,
) -> HorizontalPodAutoscaler {
    let mut metrics = Vec::new();
    let cpu_target = autoscaling.target_cpu_utilization_percentage.or_else(|| {
        if autoscaling.target_memory_utilization_percentage.is_none() {
            Some(DEFAULT_HPA_CPU_UTILIZATION)
        } else {
            None
        }
    });
    if let Some(utilization) = cpu_target {
        metrics.push(MetricSpec {
            type_: "Resource".to_owned(),
            resource: Some(ResourceMetricSource {
                name: "cpu".to_owned(),
                target: MetricTarget {
                    type_: "Utilization".to_owned(),
                    average_utilization: Some(utilization),
                    ..MetricTarget::default()
                },
            }),
            ..MetricSpec::default()
        });
    }
    if let Some(utilization) = autoscaling.target_memory_utilization_percentage {
        metrics.push(MetricSpec {
            type_: "Resource".to_owned(),
            resource: Some(ResourceMetricSource {
                name: "memory".to_owned(),
                target: MetricTarget {
                    type_: "Utilization".to_owned(),
                    average_utilization: Some(utilization),
                    ..MetricTarget::default()
                },
            }),
            ..MetricSpec::default()
        });
    }

    HorizontalPodAutoscaler {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-media-relay"),
            namespace,
            common_labels_for(instance_name, "media-relay", "suyori-media-relay"),
            None,
            owner_refs,
        ),
        spec: HorizontalPodAutoscalerSpec {
            scale_target_ref: CrossVersionObjectReference {
                api_version: Some("apps/v1".to_owned()),
                kind: "Deployment".to_owned(),
                name: format!("suyori-{instance_name}-media-relay"),
            },
            min_replicas: Some(autoscaling.min_replicas),
            max_replicas: autoscaling.max_replicas,
            metrics: Some(metrics),
            ..HorizontalPodAutoscalerSpec::default()
        },
        ..HorizontalPodAutoscaler::default()
    }
}
