//! Coordinate replicas using a single resourceVersion-guarded Kubernetes Lease.
//! Never infer another process's liveness from the difference between two wall
//! clocks. A contender must observe the same record for the entire lease period.

use futures::FutureExt;
use k8s_openapi::api::coordination::v1::{Lease, LeaseSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{MicroTime, ObjectMeta};
use kube::{
    Api, Client, ResourceExt,
    api::{ListParams, PostParams},
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use uuid::Uuid;

use crate::monitoring::Monitor;
use crate::reconciler;
use crate::{OperatorError, SuyoriInstance, SuyoriPlugin, SuyoriShelfLayout, SuyoriSmartView};

const NAME: &str = "suyori-operator";
const DURATION: i32 = 15;
const RETRY: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Observation(Option<(String, Instant)>);

impl Observation {
    fn expired(&mut self, version: String, now: Instant, duration: i32) -> bool {
        if let Some((observed, since)) = &self.0
            && *observed == version
        {
            return now.duration_since(*since) >= Duration::from_secs(duration as u64);
        }
        self.0 = Some((version, now));
        false
    }
}

struct Election {
    api: Api<Lease>,
    identity: String,
    observed: Observation,
}

impl Election {
    async fn step(&mut self) -> Result<bool, OperatorError> {
        let current = self.api.get_opt(NAME).await?;
        let create = current.is_none();
        let mut lease = current.unwrap_or_else(|| Lease {
            metadata: ObjectMeta {
                name: Some(NAME.into()),
                ..Default::default()
            },
            ..Default::default()
        });
        let version = lease.resource_version();
        if lease.metadata.deletion_timestamp.is_some() || (!create && version.is_none()) {
            return Err(OperatorError::MissingIdentity);
        }
        let spec = lease.spec.get_or_insert_with(LeaseSpec::default);
        let holder = spec.holder_identity.as_deref().filter(|s| !s.is_empty());
        let takeover = holder != Some(self.identity.as_str());
        if holder.is_some() && takeover {
            let duration = spec
                .lease_duration_seconds
                .filter(|d| *d > 0)
                .unwrap_or(DURATION);
            if !self.observed.expired(
                version.ok_or(OperatorError::MissingIdentity)?,
                Instant::now(),
                duration,
            ) {
                return Ok(false);
            }
        }
        let stamp = MicroTime(k8s_openapi::jiff::Timestamp::now());
        if takeover {
            spec.acquire_time = Some(stamp.clone());
            spec.lease_transitions = Some(if create {
                0
            } else {
                spec.lease_transitions.unwrap_or_default().saturating_add(1)
            });
        }
        spec.holder_identity = Some(self.identity.clone());
        spec.lease_duration_seconds = Some(DURATION);
        spec.renew_time = Some(stamp);
        let params = PostParams::default();
        if create {
            self.api.create(&params, &lease).await?;
        } else {
            // Full replacement carries the resourceVersion from this GET.
            self.api.replace(NAME, &params, &lease).await?;
        }
        self.observed = Observation::default();
        Ok(true)
    }

    async fn release(&self) -> Result<(), OperatorError> {
        if let Some(mut lease) = self.api.get_opt(NAME).await?
            && lease.resource_version().is_some()
            && let Some(spec) = lease.spec.as_mut()
            && spec.holder_identity.as_deref() == Some(self.identity.as_str())
        {
            spec.holder_identity = None;
            spec.renew_time = Some(MicroTime(k8s_openapi::jiff::Timestamp::now()));
            self.api
                .replace(NAME, &PostParams::default(), &lease)
                .await?;
        }
        Ok(())
    }
}

async fn prerequisites(client: &Client, ns: &str) -> Result<(), OperatorError> {
    let list = ListParams::default().limit(1);
    let instances = Api::<SuyoriInstance>::namespaced(client.clone(), ns);
    let plugins = Api::<SuyoriPlugin>::namespaced(client.clone(), ns);
    let views = Api::<SuyoriSmartView>::namespaced(client.clone(), ns);
    let shelves = Api::<SuyoriShelfLayout>::namespaced(client.clone(), ns);
    tokio::try_join!(
        instances.list_metadata(&list),
        plugins.list_metadata(&list),
        views.list_metadata(&list),
        shelves.list_metadata(&list)
    )?;
    Ok(())
}

/// Run a single-namespace operator until shutdown. Only the Lease holder runs
/// watches or reconciliation. A failed renewal immediately cancels that loop.
pub async fn supervise<F>(
    client: Client,
    namespace: &str,
    pod: &str,
    monitor: Arc<Monitor>,
    shutdown: F,
) -> Result<(), OperatorError>
where
    F: Future<Output = ()> + Send,
{
    if namespace.is_empty() || namespace.contains('/') || pod.is_empty() || pod.len() > 200 {
        return Err(OperatorError::Runtime);
    }
    let mut election = Election {
        api: Api::namespaced(client.clone(), namespace),
        // A restarted container must never inherit a previous process's lease.
        identity: format!("{pod}_{}", Uuid::new_v4()),
        observed: Observation::default(),
    };
    let mut timer = interval(RETRY);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tokio::pin!(shutdown);
    let mut controller = None;
    let mut checked = None;
    loop {
        let renew = async {
            timer.tick().await;
            let check = async {
                if checked.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(30)) {
                    prerequisites(&client, namespace).await?;
                    checked = Some(Instant::now());
                }
                election.step().await
            };
            timeout(TIMEOUT, check).await.ok().and_then(Result::ok)
        };
        let drive = async {
            if let Some(active) = controller.as_mut() {
                active.await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        let result = tokio::select! {
            biased;
            _ = &mut shutdown => break,
            result = renew => result,
            _ = drive => return Err(OperatorError::Runtime),
        };
        if result == Some(true) {
            if controller.is_none() {
                tracing::info!(namespace, "acquired operator lease");
                controller = Some(
                    reconciler::active(client.clone(), namespace.to_owned(), monitor.clone())
                        .boxed(),
                );
            }
        } else {
            if controller.take().is_some() {
                tracing::warn!(namespace, "stopped reconciling after losing operator lease");
            }
            if result.is_none() {
                tracing::warn!(namespace, "failed Kubernetes readiness or lease operation");
            }
        }
        monitor.update(result);
    }
    // Drop the watches and cancellable reconciliation workers first. A release
    // conflict or outage is safe, since contenders still wait for expiration.
    drop(controller);
    let _ = timeout(TIMEOUT, election.release()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_new_lease_version_resets_the_local_deadline() {
        let start = Instant::now();
        let mut clock = Observation::default();
        assert!(!clock.expired("1".into(), start, 15));
        assert!(!clock.expired("1".into(), start + Duration::from_secs(14), 15));
        assert!(!clock.expired("2".into(), start + Duration::from_secs(15), 15));
        assert!(clock.expired("2".into(), start + Duration::from_secs(30), 15));
    }
}
