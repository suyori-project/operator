"""Run the release image and pinned Core against PostgreSQL in a fresh kind cluster."""

import argparse
import json
import os
import re

import checks
import database
from cluster import ephemeral, wait


def pinned(package):
    def parse(value):
        pattern = rf"ghcr\.io/suyori-project/{package}@sha256:[a-f0-9]{{64}}"
        if re.fullmatch(pattern, value) is None:
            raise argparse.ArgumentTypeError(
                f"Expected a digest-pinned {package} image in ghcr.io/suyori-project"
            )
        return value

    return parse


def run(cluster, core_image):
    checks.role(cluster)
    leader = wait(
        "one elected controller and one ready standby",
        lambda: checks.healthy_pair(cluster),
    )
    database.initialize(cluster)
    cluster.apply("tests/kind/plugin.yaml")
    cluster.apply("tests/kind/views.yaml")
    instance = json.loads(
        cluster.kubectl(
            "create", "--dry-run=client", "-o", "json", "-f", "examples/instance.yaml"
        )
    )
    spec = instance["spec"]
    spec["infrastructure"]["distributed_cache"]["auth_file"] = (
        "file:///run/secrets/infra-config/backend"
    )
    spec["ranking_profiles"] = {
        "living_room": {
            "exclude_tags": ["cam", "dv_only"],
            "preferred_audio_languages": ["ja", "en-US"],
            "preferred_subtitle_languages": ["tr", "en"],
            "preferred_groups": ["Studio Two", "Collective"],
            "blocked_groups": ["Other"],
            "min_episode_size_bytes": 1048576,
            "max_episode_size_bytes": 8589934592,
            "min_bitrate_kbps": 100,
            "max_bitrate_kbps": 20000,
            "discovery_cache_ttl_seconds": 0,
            "indexer_budgets": {"search": {"timeout_ms": 1800}},
        }
    }
    if core_image:
        spec["image"] = core_image
    cluster.kubectl("apply", "--server-side", "-f", "-", stdin=json.dumps(instance))
    digest = wait(
        "Core readiness and current generation",
        lambda: checks.ready(cluster),
        timeout=240,
    )
    checks.validate(cluster, digest, core_image)
    checks.ranking(cluster, digest, spec["ranking_profiles"])
    cluster.kubectl("delete", "pod", leader, "--wait=false")
    wait(
        "leader replacement and recovery", lambda: checks.healthy_pair(cluster, leader)
    )
    checks.suspend(cluster)
    checks.recover(cluster, digest)
    checks.cleanup(cluster)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--operator-image",
        type=pinned("operator"),
        help="Use a published GHCR digest instead of building locally",
    )
    parser.add_argument(
        "--core-image",
        type=pinned("core"),
        help="Set the Core digest used by the instance before its first reconciliation",
    )
    options = parser.parse_args()
    with ephemeral(options.operator_image) as test_cluster:
        run(test_cluster, options.core_image)
    print("Removed ephemeral kind cluster", flush=True)
