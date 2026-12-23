//! Focused HTTP fixtures for concurrency guards and lifecycle ordering.
//! The separate kind job exercises the container under real RBAC and watches.

use super::*;
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use kube::runtime::controller::Action;
use std::sync::{Arc, Mutex};
use suyori_operator::reconciler::{FIELD_MANAGER, FINALIZER, ReconcileContext, reconcile};

#[derive(Clone, Copy)]
enum StateOfChild {
    Owned,
    Foreign,
    Missing,
    Rolling,
}

struct Request {
    verb: Method,
    target: Uri,
    media: String,
    body: Value,
}

#[derive(Clone)]
struct Server {
    instance: SuyoriInstance,
    state: StateOfChild,
    requests: Arc<Mutex<Vec<Request>>>,
}

fn instance() -> SuyoriInstance {
    let mut instance = sample_ha_instance();
    instance.metadata.resource_version = Some("17".into());
    instance.metadata.generation = Some(5);
    instance.metadata.finalizers = Some(vec!["example.test/other".into(), FINALIZER.into()]);
    instance
}

async fn serve(
    State(ctx): State<Server>,
    verb: Method,
    target: Uri,
    headers: HeaderMap,
    bytes: Bytes,
) -> (
    StatusCode,
    [(axum::http::header::HeaderName, &'static str); 1],
    String,
) {
    let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let path = target.path();
    let mut status = StatusCode::OK;
    let response = match (verb.as_str(), path) {
        ("GET", p) if p.ends_with("/suyoriplugins") => {
            json!({"metadata":{},"items":sample_plugins()})
        }
        ("GET", p) if p.ends_with("/suyoricatalogs") => {
            json!({"metadata":{},"items":sample_catalogs()})
        }
        ("GET", p) if p.ends_with("/suyorismartviews") => {
            json!({"metadata":{},"items":sample_smart_views()})
        }
        ("GET", p) if p.ends_with("/suyorishelflayouts") => {
            json!({"metadata":{},"items":sample_shelf_layouts()})
        }
        ("GET", p)
            if matches!(ctx.state, StateOfChild::Owned | StateOfChild::Rolling)
                && ctx.instance.spec.media_relay.is_none()
                && (p.contains("media-relay") || p.contains("relay-control")) =>
        {
            status = StatusCode::NOT_FOUND;
            json!({"kind":"Status","apiVersion":"v1","status":"Failure","code":404,"reason":"NotFound","message":"missing"})
        }
        ("GET", _) if matches!(ctx.state, StateOfChild::Missing) => {
            status = StatusCode::NOT_FOUND;
            json!({"kind":"Status","apiVersion":"v1","status":"Failure","code":404,"reason":"NotFound","message":"missing"})
        }
        ("GET", _) => {
            let owner = if matches!(ctx.state, StateOfChild::Foreign) {
                "different-uid"
            } else {
                ctx.instance.metadata.uid.as_deref().unwrap()
            };
            json!({"metadata":{"name":path.rsplit('/').next(),"namespace":"suyori","uid":"child","resourceVersion":"33",
                "ownerReferences":[{"controller":true,"uid":owner,"apiVersion":"suyori.io/v1alpha1","name":"prod","kind":"SuyoriInstance"}]}})
        }
        ("PATCH", p) if p.contains("/suyoriinstances/") => {
            serde_json::to_value(&ctx.instance).unwrap()
        }
        ("PATCH", p) if p.contains("/deployments/") => {
            let mut deployment = body.clone();
            deployment["metadata"]["generation"] = json!(2);
            let generation = if matches!(ctx.state, StateOfChild::Rolling) {
                1
            } else {
                2
            };
            deployment["status"] = json!({"readyReplicas":3,"availableReplicas":3,"updatedReplicas":3,"replicas":3,"observedGeneration":generation});
            deployment
        }
        ("DELETE", _) => json!({"kind":"Status","apiVersion":"v1","status":"Success","code":200}),
        _ => body.clone(),
    };
    let media = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    ctx.requests.lock().unwrap().push(Request {
        verb,
        target,
        media,
        body,
    });
    (
        status,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        response.to_string(),
    )
}

async fn run(
    input: SuyoriInstance,
    state: StateOfChild,
) -> (Result<Action, OperatorError>, Vec<Request>) {
    let ctx = Server {
        instance: input.clone(),
        state,
        requests: Arc::default(),
    };
    let router = Router::new().fallback(serve).with_state(ctx.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
    let result = reconcile(Arc::new(input), Arc::new(ReconcileContext::new(client))).await;
    task.abort();
    let calls = std::mem::take(&mut *ctx.requests.lock().unwrap());
    (result, calls)
}

#[tokio::test]
async fn installs_finalizer_before_children_and_removes_only_its_own() {
    let mut inst = instance();
    inst.metadata.finalizers.as_mut().unwrap().pop();
    let (result, calls) = run(inst, StateOfChild::Missing).await;
    assert_eq!(result.unwrap(), Action::await_change());
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].body["metadata"]["resourceVersion"], "17");
    assert_eq!(
        calls[0].body["metadata"]["finalizers"],
        json!(["example.test/other", FINALIZER])
    );
    for state in [StateOfChild::Foreign, StateOfChild::Missing] {
        let mut inst = instance();
        inst.metadata.deletion_timestamp =
            Some(k8s_openapi::apimachinery::pkg::apis::meta::v1::Time(
                k8s_openapi::jiff::Timestamp::now(),
            ));
        let (result, calls) = run(inst, state).await;
        assert_eq!(result.unwrap(), Action::await_change());
        assert_eq!(calls.iter().filter(|c| c.verb == Method::PATCH).count(), 1);
        assert!(!calls.iter().any(|c| c.verb == Method::DELETE));
        assert_eq!(
            calls.last().unwrap().body["metadata"]["finalizers"],
            json!(["example.test/other"])
        );
    }
}

#[tokio::test]
async fn deletion_waits_for_foreground_cleanup_with_uid_preconditions() {
    let mut inst = instance();
    inst.metadata.deletion_timestamp = Some(k8s_openapi::apimachinery::pkg::apis::meta::v1::Time(
        k8s_openapi::jiff::Timestamp::now(),
    ));
    let (result, calls) = run(inst, StateOfChild::Owned).await;
    assert!(result.is_ok());
    let deletes: Vec<_> = calls.iter().filter(|c| c.verb == Method::DELETE).collect();
    assert_eq!(deletes.len(), 1);
    let delete = deletes[0];
    assert!(
        delete
            .target
            .path()
            .ends_with("/deployments/suyori-prod-core")
    );
    assert_eq!(
        delete.body["preconditions"],
        json!({"resourceVersion":"33","uid":"child"})
    );
    assert_eq!(delete.body["propagationPolicy"], "Foreground");
}

#[tokio::test]
async fn media_relay_ssa_orders_isolation_and_hpa_and_cleans_up_on_disable() {
    let mut inst = instance();
    inst.spec.media_relay = Some(MediaRelaySpec {
        image: "ghcr.io/suyori-project/media-relay:v1.1.0".to_owned(),
        replicas: 1,
        resources: Default::default(),
        port: 8082,
        control_port: 9091,
        public_base_url: "/media".to_owned(),
        internal_base_url: None,
        control_endpoint: None,
        ticket_signing_secret_ref: MediaRelaySecretRef {
            name: "suyori-prod-media-relay".to_owned(),
            ticket_signing_key: "ticket-signing-key".to_owned(),
            control_auth_token_key: None,
        },
        ticket_ttl_seconds: None,
        revocation: None,
        max_concurrent_streams: None,
        autoscaling: Some(MediaRelayAutoscalingSpec {
            min_replicas: 1,
            max_replicas: 4,
            target_cpu_utilization_percentage: Some(75),
            target_memory_utilization_percentage: None,
        }),
    });
    let (result, requests) = run(inst, StateOfChild::Owned).await;
    assert_eq!(
        result.unwrap(),
        Action::requeue(suyori_operator::reconciler::DEFAULT_REQUEUE_SUCCESS)
    );
    let calls: Vec<_> = requests
        .iter()
        .filter(|r| r.verb == Method::PATCH)
        .collect();
    let paths: Vec<&str> = calls.iter().map(|c| c.target.path()).collect();
    let expected_suffixes = [
        "networkpolicies/suyori-prod-ops-isolation",
        "networkpolicies/suyori-prod-media-relay-ingress",
        "configmaps/suyori-prod-config",
        "services/suyori-prod-public",
        "services/suyori-prod-ops",
        "services/suyori-prod-relay-control",
        "services/suyori-prod-media-relay",
        "deployments/suyori-prod-media-relay",
        "horizontalpodautoscalers/suyori-prod-media-relay",
        "deployments/suyori-prod-core",
        "suyoriinstances/prod/status",
    ];
    assert_eq!(paths.len(), expected_suffixes.len());
    for (path, suffix) in paths.iter().zip(expected_suffixes) {
        assert!(
            path.ends_with(suffix),
            "expected path ending with {suffix}, got {path}"
        );
    }

    // Disabling media_relay prunes owned relay Deployment, Services, HPA, and NetworkPolicy.
    let disabled = instance();
    let ctx = Server {
        instance: disabled.clone(),
        state: StateOfChild::Owned,
        requests: Arc::default(),
    };
    let router = Router::new()
        .fallback(
            |State(ctx): State<Server>,
             verb: Method,
             target: Uri,
             headers: HeaderMap,
             bytes: Bytes| async move {
                // Pretend previously reconciled relay objects still exist and are owned by prod.
                let mut patched_ctx = ctx.clone();
                if verb == Method::GET
                    && (target.path().contains("media-relay")
                        || target.path().contains("relay-control"))
                {
                    patched_ctx.state = StateOfChild::Missing;
                    // Return owned metadata for stale relay children so prune issues DELETEs.
                    let owner = ctx.instance.metadata.uid.as_deref().unwrap();
                    let response = json!({"metadata":{"name":target.path().rsplit('/').next(),"namespace":"suyori","uid":"child","resourceVersion":"33",
                        "ownerReferences":[{"controller":true,"uid":owner,"apiVersion":"suyori.io/v1alpha1","name":"prod","kind":"SuyoriInstance"}]}});
                    ctx.requests.lock().unwrap().push(Request {
                        verb,
                        target,
                        media: String::new(),
                        body: Value::Null,
                    });
                    return (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/json")],
                        response.to_string(),
                    );
                }
                serve(State(patched_ctx), verb, target, headers, bytes).await
            },
        )
        .with_state(ctx.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = kube::Client::try_from(kube::Config::new(url.parse().unwrap())).unwrap();
    let prune_result = reconcile(Arc::new(disabled), Arc::new(ReconcileContext::new(client))).await;
    task.abort();
    assert!(prune_result.is_ok());
    let calls = std::mem::take(&mut *ctx.requests.lock().unwrap());
    let delete_paths: Vec<&str> = calls
        .iter()
        .filter(|r| r.verb == Method::DELETE)
        .map(|r| r.target.path())
        .collect();
    // Deletes HPA and Deployment first; waits for foreground Deployment removal before Services/NP.
    assert_eq!(delete_paths.len(), 2);
    assert!(delete_paths[0].ends_with("/horizontalpodautoscalers/suyori-prod-media-relay"));
    assert!(delete_paths[1].ends_with("/deployments/suyori-prod-media-relay"));
    assert_eq!(
        calls
            .iter()
            .find(|r| r.verb == Method::DELETE && r.target.path().contains("/deployments/"))
            .unwrap()
            .body["propagationPolicy"],
        "Foreground"
    );
}

#[tokio::test]
async fn guarded_ssa_orders_isolation_first_and_requires_a_current_rollout() {
    for (state, expected) in [
        (StateOfChild::Owned, "Ready"),
        (StateOfChild::Rolling, "Degraded"),
    ] {
        let (result, requests) = run(instance(), state).await;
        assert_eq!(
            result.unwrap(),
            Action::requeue(suyori_operator::reconciler::DEFAULT_REQUEUE_SUCCESS)
        );
        let calls: Vec<_> = requests
            .iter()
            .filter(|r| r.verb == Method::PATCH)
            .collect();
        assert_eq!(calls.len(), 6);
        let paths = [
            "networkpolicies/suyori-prod-ops-isolation",
            "configmaps/suyori-prod-config",
            "services/suyori-prod-public",
            "services/suyori-prod-ops",
            "deployments/suyori-prod-core",
            "suyoriinstances/prod/status",
        ];
        for (call, path) in calls.iter().zip(paths) {
            assert!(call.target.path().ends_with(path));
            assert_eq!(call.media, "application/apply-patch+yaml");
            let query = call.target.query().unwrap();
            assert!(query.contains(&format!("fieldManager={FIELD_MANAGER}")));
            assert!(query.contains("force=true"));
            let version = if path.ends_with("/status") {
                "17"
            } else {
                "33"
            };
            assert_eq!(call.body["metadata"]["resourceVersion"], version);
        }
        let status = &calls[5].body["status"];
        assert_eq!(status["phase"], expected);
        assert_eq!(status["ready_replicas"], 3);
        assert_eq!(status["observed_generation"], 5);
        assert_eq!(status["config_sha256"].as_str().unwrap().len(), 64);
    }
}

#[tokio::test]
async fn schema_status_names_the_rule_without_echoing_the_profile_or_values() {
    let mut input = instance();
    input.spec.ranking_profiles.insert(
        "sample_profile_marker".into(),
        RankingProfileSpec {
            preferred_groups: vec!["sample_group_marker".into(); 2],
            ..Default::default()
        },
    );
    let (result, calls) = run(input, StateOfChild::Owned).await;
    assert!(matches!(
        result,
        Err(OperatorError::SchemaValidationFailed { .. })
    ));
    let writes: Vec<_> = calls.iter().filter(|r| r.verb != Method::GET).collect();
    assert_eq!(writes.len(), 1);
    assert!(writes[0].target.path().ends_with("/status"));
    let status = &writes[0].body["status"];
    assert_eq!(status["phase"], "InvalidConfig");
    assert_eq!(status["observed_generation"], 5);
    let message = status["message"].as_str().expect("diagnostic");
    assert!(message.contains("config.yaml"));
    assert!(message.contains("preferred_groups"));
    assert!(message.contains("uniqueItems"));
    assert!(!message.contains("sample_profile_marker"));
    assert!(!message.contains("sample_group_marker"));
}

#[tokio::test]
async fn rejects_foreign_objects_and_invalid_ha_without_touching_workloads() {
    let mut invalid = instance();
    invalid.spec.infrastructure.event_bus.backend = InfraBackendKind::InMemory;
    for (instance, state, phase) in [
        (instance(), StateOfChild::Foreign, "OwnershipConflict"),
        (invalid, StateOfChild::Owned, "InvalidConfig"),
    ] {
        let (result, calls) = run(instance, state).await;
        assert!(result.is_err());
        let writes: Vec<_> = calls.iter().filter(|r| r.verb != Method::GET).collect();
        assert_eq!(writes.len(), 1);
        assert!(writes[0].target.path().ends_with("/status"));
        assert_eq!(writes[0].body["status"]["phase"], phase);
    }
}
