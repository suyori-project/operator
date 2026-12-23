"""Exercise live API defaults, RBAC, probes, Lease transitions and ownership."""

import json

from cluster import NAMESPACE, wait


def role(cluster):
    user = f"--as=system:serviceaccount:{NAMESPACE}:suyori-operator"
    for verb, resource, expected in [
        ("get", "secrets", "no"),
        ("list", "secrets", "no"),
        ("delete", "suyoriinstances", "no"),
        ("update", "leases/other", "no"),
        ("create", "deployments", "yes"),
        ("create", "horizontalpodautoscalers.autoscaling", "yes"),
        ("patch", "horizontalpodautoscalers.autoscaling", "yes"),
        ("delete", "horizontalpodautoscalers.autoscaling", "yes"),
        ("list", "suyoricatalogs", "yes"),
        ("watch", "suyoricatalogs", "yes"),
        ("update", "leases/suyori-operator", "yes"),
    ]:
        assert (
            cluster.kubectl("auth", "can-i", verb, resource, user, check=False)
            == expected
        )
    assert (
        cluster.kubectl(
            "auth",
            "can-i",
            "watch",
            "suyoriinstances",
            "--all-namespaces",
            user,
            check=False,
        )
        == "no"
    )
    print("Passed namespace and Secret RBAC", flush=True)


def holder(cluster):
    lease = cluster.resource("lease", "suyori-operator") or {}
    return lease.get("spec", {}).get("holderIdentity", "").partition("_")[0]


def operator_pods(cluster):
    pods = json.loads(
        cluster.kubectl(
            "get", "pods", "-l", "app.kubernetes.io/name=suyori-operator", "-o", "json"
        )
    )
    return [
        p["metadata"]["name"]
        for p in pods["items"]
        if "deletionTimestamp" not in p["metadata"]
    ]


def healthy_pair(cluster, previous=None):
    names = operator_pods(cluster)
    leader = holder(cluster)
    if len(names) != 2 or leader not in names or leader == previous:
        return False
    for name in names:
        metrics = cluster.proxy("pods", name, 8081, "metrics")
        if (
            f"suyori_operator_leader {int(name == leader)}" not in metrics
            or "suyori_operator_ready 1" not in metrics
        ):
            return False
        for path in ["healthz", "readyz"]:
            cluster.kubectl(
                "get",
                f"--raw=/api/v1/namespaces/{NAMESPACE}/pods/{name}:8081/proxy/{path}",
            )
    return leader


def suspend(cluster):
    # Temporarily withdraw access to the election Lease. Both processes must
    # remain live and stop advertising readiness until they can renew again.
    name = "suyori-operator"
    role = cluster.resource("role", name)
    rules = role["rules"]
    restricted = [rule for rule in rules if "leases" not in rule["resources"]]
    assert len(restricted) < len(rules)
    cluster.patch("role", name, {"rules": restricted})

    def paused():
        names = operator_pods(cluster)
        if len(names) != 2:
            return False
        for pod in names:
            metrics = cluster.proxy("pods", pod, 8081, "metrics")
            if (
                "suyori_operator_leader 0" not in metrics
                or "suyori_operator_ready 0" not in metrics
            ):
                return False
            cluster.kubectl(
                "get",
                f"--raw=/api/v1/namespaces/{NAMESPACE}/pods/{pod}:8081/proxy/healthz",
            )
        return True

    wait("withdrawn Lease access clears leadership and readiness", paused)
    cluster.patch("role", name, {"rules": rules})
    wait("leadership after Lease access restored", lambda: healthy_pair(cluster))


def ready(cluster):
    instance = cluster.resource("suyoriinstance", "example")
    status = instance.get("status", {})
    if (
        status.get("phase") != "Ready"
        or status.get("ready_replicas") != 1
        or status.get("observed_generation") != instance["metadata"]["generation"]
    ):
        return False
    deploy = cluster.resource("deployment", "suyori-example-core")
    if deploy["spec"]["template"]["metadata"]["annotations"][
        "suyori.io/config-sha256"
    ] != status.get("config_sha256"):
        return False
    return status.get("config_sha256")


def validate(cluster, digest, core_image):
    inst = cluster.resource("suyoriinstance", "example")
    assert "suyori.io/cleanup" in inst["metadata"]["finalizers"]
    config = cluster.resource("configmap", "suyori-example-config")
    assert config["metadata"]["annotations"]["suyori.io/config-sha256"] == digest
    assert set(config["data"]) == {
        "config.yaml",
        "catalogs.yaml",
        "shelves.yaml",
        "smart-views.yaml",
    }
    assert "catalog_files:" in config["data"]["config.yaml"]
    assert "type: local_canonical" in config["data"]["catalogs.yaml"]
    deployment = cluster.resource("deployment", "suyori-example-core")
    assert (
        deployment["metadata"]["ownerReferences"][0]["uid"] == inst["metadata"]["uid"]
    )
    pod = deployment["spec"]["template"]["spec"]
    container = pod["containers"][0]
    assert inst["spec"]["image"].startswith("ghcr.io/suyori-project/core@sha256:")
    assert container["image"] == inst["spec"]["image"]
    if core_image:
        assert container["image"] == core_image
    assert pod["automountServiceAccountToken"] is False
    assert container["securityContext"]["readOnlyRootFilesystem"]
    assert container["readinessProbe"]["httpGet"]["path"] == "/readyz"
    assert container["resources"]["requests"]["cpu"] == "100m"
    mounts = {
        m["name"]: m["mountPath"] for m in container["volumeMounts"] if m["readOnly"]
    }
    projections = {}
    for volume in pod["volumes"]:
        if "secret" in volume:
            projected = volume["secret"]
            assert projected["defaultMode"] == 0o440
            projections[mounts[volume["name"]]] = {i["key"] for i in projected["items"]}
    assert projections == {
        "/run/secrets/postgres": {"dsn", "ca.crt"},
        "/run/secrets/security": {"token-kek", "session-signing-key"},
        "/run/secrets/notification-config": {"signing-key"},
        "/run/secrets/infra-config": {"backend"},
    }
    for name, port in [("public", 8080), ("ops", 9090)]:
        ports = cluster.resource("service", f"suyori-example-{name}")["spec"]["ports"]
        assert len(ports) == 1 and ports[0]["port"] == port
    policy = cluster.resource("networkpolicy", "suyori-example-ops-isolation")
    ingress = {r["ports"][0]["port"]: r for r in policy["spec"]["ingress"]}
    assert set(ingress) == {"public", "ops"}
    assert "from" not in ingress["public"]
    rule = ingress["ops"]
    assert {
        peer["podSelector"]["matchLabels"]["app.kubernetes.io/component"]
        for peer in rule["from"]
    } == {"ops-ui", "monitoring"}
    wait(
        "Core PostgreSQL readiness",
        lambda: (
            json.loads(
                cluster.proxy("services", "suyori-example-public", "public", "readyz")
                or "{}"
            ).get("status")
            == "ready"
        ),
    )


def ranking(cluster, digest, profiles):
    instance = cluster.resource("suyoriinstance", "example")
    assert instance["spec"]["ranking_profiles"] == profiles
    config = cluster.resource("configmap", "suyori-example-config")["data"]
    assert "builtin: sequels_you_missed" in config["smart-views.yaml"]
    assert "smart_view_ref: new_sequels" in config["shelves.yaml"]
    assert "discovery_cache_ttl_seconds: 0" in config["config.yaml"]
    assert "timeout_ms: 1800" in config["config.yaml"]

    def rollout():
        deployment = cluster.resource("deployment", "suyori-example-core")
        metadata = deployment["metadata"]
        return metadata["uid"], metadata["generation"]

    original = rollout()

    def invalid(field):
        current = cluster.resource("suyoriinstance", "example")
        status = current["status"]
        if status["observed_generation"] != current["metadata"]["generation"]:
            return False
        assert status["phase"] == "InvalidConfig"
        assert field in status["message"]
        assert status["config_sha256"] == digest and status["ready_replicas"] == 1
        assert cluster.resource("configmap", "suyori-example-config")["data"] == config
        assert rollout() == original
        return status

    def patch(values):
        cluster.patch(
            "suyoriinstance",
            "example",
            {"spec": {"ranking_profiles": {"living_room": values}}},
        )

    # Duplicates pass Kubernetes admission but fail the compiled schema.
    # Inspect the actual status and both controllers' logs without printing them.
    marker = "sample_group_marker"

    def logged_rejection():
        messages = [cluster.kubectl("logs", pod) for pod in operator_pods(cluster)]
        assert len(messages) == 2
        for message in messages:
            assert marker not in message and "living_room" not in message
        return any("configuration rejected" in message for message in messages)

    patch({"preferred_groups": [marker, marker]})
    status = wait("duplicate preferences rejected", lambda: invalid("schema"))
    assert marker not in json.dumps(status)
    assert "living_room" not in status["message"]
    for part in ("config.yaml", "preferred_groups", "uniqueItems"):
        assert part in status["message"]
    wait("input omitted from controller logs", logged_rejection)
    patch({"preferred_groups": profiles["living_room"]["preferred_groups"]})
    wait("preference recovery", lambda: ready(cluster) == digest)

    for field, value, label in [
        ("min_bitrate_kbps", 20001, "inverted bitrate bounds"),
        ("min_episode_size_bytes", 8589934593, "inverted episode size bounds"),
    ]:
        patch({field: value})
        wait(f"{label} rejected", lambda field=field: invalid(field))
        patch({field: profiles["living_room"][field]})
        wait("ranking profile recovery", lambda: ready(cluster) == digest)

    for plugin in ["notifications", "missing"]:
        patch({"indexer_budgets": {plugin: {"timeout_ms": 1000}}})
        wait(f"budget for {plugin} rejected", lambda: invalid("indexer_budgets"))
        patch({"indexer_budgets": {plugin: None}})
        wait("indexer budget recovery", lambda: ready(cluster) == digest)


def recover(cluster, digest):
    def update(backend, port):
        cluster.patch(
            "suyoriinstance",
            "example",
            {
                "spec": {
                    "public_port": port,
                    "infrastructure": {"event_bus": {"backend": backend}},
                }
            },
        )

    update("in_memory", 8080)
    wait(
        "invalid HA status",
        lambda: (
            cluster.resource("suyoriinstance", "example")["status"].get("phase")
            == "InvalidConfig"
        ),
    )
    assert (
        cluster.resource("configmap", "suyori-example-config")["metadata"][
            "annotations"
        ]["suyori.io/config-sha256"]
        == digest
    )
    update("postgres", 8181)
    new_digest = wait("rollout after port change", lambda: ready(cluster))
    assert new_digest != digest
    public = "suyori-example-public"
    service = cluster.resource("service", public)
    assert [p["port"] for p in service["spec"]["ports"]] == [8181]
    cluster.kubectl("delete", "service", public, "--wait=false")
    wait(
        "deleted Service repair",
        lambda: (
            (cluster.resource("service", public) or {}).get("metadata", {}).get("uid")
            not in (None, service["metadata"]["uid"])
        ),
    )
    cluster.kubectl("delete", "suyoriplugin", "notifications", "--wait=false")

    def pruned():
        pod = cluster.resource("deployment", "suyori-example-core")["spec"]["template"][
            "spec"
        ]
        return all(
            v.get("secret", {}).get("secretName") != "notification-config"
            for v in pod["volumes"]
        )

    wait("obsolete mount pruning", pruned)

    def rolled_out():
        current = ready(cluster)
        return current and current != new_digest

    wait("rollout without plugin", rolled_out)


def cleanup(cluster):
    cluster.kubectl("delete", "suyoriinstance", "example", "--wait=false")
    kinds = [
        ("deployment", "core"),
        ("service", "public"),
        ("service", "ops"),
        ("configmap", "config"),
        ("networkpolicy", "ops-isolation"),
    ]
    wait(
        "finalized instance deletion",
        lambda: cluster.resource("suyoriinstance", "example") is None,
    )
    for kind, suffix in kinds:
        assert cluster.resource(kind, f"suyori-example-{suffix}") is None
    assert cluster.resource("suyoricatalog", "local") is not None
    assert cluster.resource("suyorismartview", "watched") is not None
    assert cluster.resource("suyorishelflayout", "home") is not None
    assert (
        cluster.kubectl("get", "secret", "security", "-o", "name") == "secret/security"
    )
    assert (
        cluster.resource("deployment", "postgres-test")["status"]["readyReplicas"] == 1
    )
    print("Passed deletion of owned children only", flush=True)
