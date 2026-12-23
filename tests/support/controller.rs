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
    assert_eq!(calls.len(), 2);
    let delete = &calls[1];
    assert_eq!(delete.verb, Method::DELETE);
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
