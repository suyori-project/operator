//! Public and management services with isolated operations ingress.

use super::{build_object_meta, common_labels, core_selector_labels, media_relay_selector_labels};
use k8s_openapi::api::core::v1::{Service, ServicePort, ServiceSpec};
use k8s_openapi::api::networking::v1::{
    NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicyPeer, NetworkPolicyPort,
    NetworkPolicySpec,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use std::collections::BTreeMap;

pub(super) fn build_public_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    public_port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-public"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(core_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("public".to_owned()),
                port: i32::from(public_port),
                target_port: Some(IntOrString::String("public".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

pub(super) fn build_ops_service(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    ops_port: u16,
) -> Service {
    Service {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-ops"),
            namespace,
            common_labels(instance_name, "core-ops"),
            None,
            owner_refs,
        ),
        spec: Some(ServiceSpec {
            type_: Some("ClusterIP".to_owned()),
            selector: Some(core_selector_labels(instance_name)),
            ports: Some(vec![ServicePort {
                name: Some("ops".to_owned()),
                port: i32::from(ops_port),
                target_port: Some(IntOrString::String("ops".to_owned())),
                protocol: Some("TCP".to_owned()),
                ..ServicePort::default()
            }]),
            ..ServiceSpec::default()
        }),
        ..Service::default()
    }
}

// Named ports follow each pod's actual listeners. A rolling port change must
// never make an older replica's ops port reachable via the public rule.
pub(super) fn build_network_policy(
    instance_name: &str,
    namespace: Option<&str>,
    owner_refs: &[OwnerReference],
    has_media_relay: bool,
) -> NetworkPolicy {
    let ops_ui_peer = NetworkPolicyPeer {
        pod_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "app.kubernetes.io/component".to_owned(),
                "ops-ui".to_owned(),
            )])),
            ..LabelSelector::default()
        }),
        ..NetworkPolicyPeer::default()
    };

    let monitoring_peer = NetworkPolicyPeer {
        pod_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "app.kubernetes.io/component".to_owned(),
                "monitoring".to_owned(),
            )])),
            ..LabelSelector::default()
        }),
        ..NetworkPolicyPeer::default()
    };

    let mut ingress = vec![
        NetworkPolicyIngressRule {
            ports: Some(vec![NetworkPolicyPort {
                protocol: Some("TCP".to_owned()),
                port: Some(IntOrString::String("public".into())),
                ..NetworkPolicyPort::default()
            }]),
            from: None,
        },
        NetworkPolicyIngressRule {
            ports: Some(vec![NetworkPolicyPort {
                protocol: Some("TCP".to_owned()),
                port: Some(IntOrString::String("ops".into())),
                ..NetworkPolicyPort::default()
            }]),
            from: Some(vec![ops_ui_peer, monitoring_peer]),
        },
    ];
    if has_media_relay {
        let media_relay_peer = NetworkPolicyPeer {
            pod_selector: Some(LabelSelector {
                match_labels: Some(media_relay_selector_labels(instance_name)),
                ..LabelSelector::default()
            }),
            ..NetworkPolicyPeer::default()
        };
        ingress.push(NetworkPolicyIngressRule {
            ports: Some(vec![NetworkPolicyPort {
                protocol: Some("TCP".to_owned()),
                port: Some(IntOrString::String("relay-control".into())),
                ..NetworkPolicyPort::default()
            }]),
            from: Some(vec![media_relay_peer]),
        });
    }

    NetworkPolicy {
        metadata: build_object_meta(
            format!("suyori-{instance_name}-ops-isolation"),
            namespace,
            common_labels(instance_name, "core"),
            None,
            owner_refs,
        ),
        spec: Some(NetworkPolicySpec {
            pod_selector: Some(LabelSelector {
                match_labels: Some(core_selector_labels(instance_name)),
                ..LabelSelector::default()
            }),
            policy_types: Some(vec!["Ingress".to_owned()]),
            ingress: Some(ingress),
            ..NetworkPolicySpec::default()
        }),
    }
}
