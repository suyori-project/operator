"""A disposable, self-contained kind cluster. Never use the current kubeconfig."""

import contextlib
import json
import os
import re
import secrets
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NAMESPACE = "operator-test"
IMAGE = "ghcr.io/suyori-project/operator"
ENGINE = os.environ.get("CONTAINER_RUNTIME", "docker")
NODE = "docker.io/kindest/node:v1.36.4@sha256:099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed"


def wait(label, condition, timeout=120):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        value = condition()
        if value:
            print(f"Passed {label}", flush=True)
            return value
        time.sleep(2)
    raise RuntimeError(f"Timed out checking {label}")


class Cluster:
    def __init__(self, folder):
        self.folder = folder
        self.name = "suyori-" + secrets.token_hex(6)
        self.config = folder / "kubeconfig"
        self.env = dict(
            os.environ, KUBECONFIG=str(self.config), KIND_EXPERIMENTAL_PROVIDER=ENGINE
        )
        self.isolated = False

    def command(self, *args, **options):
        return subprocess.run(args, cwd=ROOT, env=self.env, check=True, **options)

    def kubectl(self, *args, stdin=None, check=True):
        if not self.config.is_file() or (
            not self.isolated and args[:2] != ("config", "view")
        ):
            raise RuntimeError("Missing isolated kubeconfig")
        command = [
            "kubectl",
            "--kubeconfig",
            str(self.config),
            "--cache-dir",
            str(self.folder / "cache"),
            "--context",
            f"kind-{self.name}",
            "--request-timeout=30s",
            "--namespace",
            NAMESPACE,
            *args,
        ]
        result = subprocess.run(
            command,
            cwd=ROOT,
            env=self.env,
            capture_output=True,
            text=True,
            input=stdin,
            timeout=45,
            check=False,
        )
        if check and result.returncode:
            # No Secret YAML, customer configuration, or kube credentials in CI errors.
            if "secret" in args:
                raise RuntimeError("Could not create fixture Secret")
            raise RuntimeError(f"kubectl {args[0]} failed: {result.stderr[-600:]}")
        return result.stdout.strip()

    def resource(self, kind, name):
        output = self.kubectl("get", kind, name, "-o", "json", "--ignore-not-found")
        return json.loads(output) if output else None

    def apply(self, source):
        self.kubectl("apply", "--server-side", "-f", str(source))

    def patch(self, kind, name, changes):
        self.kubectl(
            "patch",
            kind,
            name,
            "--type=merge",
            "--patch-file",
            "/dev/stdin",
            stdin=json.dumps(changes),
        )

    def proxy(self, kind, name, port, path):
        return self.kubectl(
            "get",
            f"--raw=/api/v1/namespaces/{NAMESPACE}/{kind}/{name}:{port}/proxy/{path}",
            check=False,
        )

    def install(self, image):
        if image:
            self.command(ENGINE, "pull", image)
            replacement = {"name": IMAGE, "digest": image.split("@", 1)[1]}
        else:
            image = f"{IMAGE}:{self.name}"
            self.command(ENGINE, "build", "-t", image, ".")
            # image-archive works with both rootless Podman and Docker.
            archive = self.folder / "operator.tar"
            self.command(ENGINE, "save", "--output", archive, image)
            self.command("kind", "load", "image-archive", "--name", self.name, archive)
            replacement = {"name": IMAGE, "newTag": self.name}

        generated = self.command(
            ENGINE,
            "run",
            "--rm",
            "--network=none",
            "--read-only",
            image,
            "crds",
            stdout=subprocess.PIPE,
        ).stdout
        assert generated == (ROOT / "config/crd/suyori.io.yaml").read_bytes(), (
            "CRD drift"
        )
        self.kubectl("create", "namespace", NAMESPACE)
        self.kubectl("apply", "--server-side", "-k", "config/crd")
        for plural in [
            "suyoriinstances",
            "suyoriplugins",
            "suyoricatalogs",
            "suyorismartviews",
            "suyorishelflayouts",
        ]:
            self.kubectl(
                "wait",
                "--for=condition=Established",
                "--timeout=20s",
                f"crd/{plural}.suyori.io",
            )
        overlay = self.folder / "overlay"
        shutil.copytree(ROOT / "config/manager", overlay / "manager")
        (overlay / "kustomization.yaml").write_text(
            json.dumps(
                {
                    "apiVersion": "kustomize.config.k8s.io/v1beta1",
                    "kind": "Kustomization",
                    "namespace": NAMESPACE,
                    "resources": ["manager"],
                    "images": [replacement],
                }
            )
        )
        self.kubectl("apply", "--server-side", "-k", str(overlay))
        assert (
            self.resource("deployment", "suyori-operator")["spec"]["template"]["spec"][
                "containers"
            ][0]["image"]
            == image
        )

    def diagnostics(self):
        # Show phases and image pull / readiness reason codes only.
        items = json.loads(
            self.kubectl("get", "pods", "-o", "json", check=False) or "{}"
        ).get("items", [])
        for pod in items:
            status = pod.get("status", {})
            print(pod["metadata"]["name"], status.get("phase"))
            for entry in status.get("containerStatuses", []):
                for state, info in entry.get("state", {}).items():
                    print(
                        entry["name"], state, info.get("reason"), entry["restartCount"]
                    )


@contextlib.contextmanager
def ephemeral(image):
    with tempfile.TemporaryDirectory() as folder:
        cluster = Cluster(Path(folder))
        names = cluster.command(
            "kind", "get", "clusters", capture_output=True, text=True
        ).stdout.splitlines()
        if cluster.name in names or cluster.config.exists():
            raise RuntimeError("Not a new disposable cluster")
        try:
            cluster.command(
                "kind",
                "create",
                "cluster",
                "--name",
                cluster.name,
                "--image",
                NODE,
                "--kubeconfig",
                str(cluster.config),
                "--wait",
                "150s",
            )
            endpoint = cluster.kubectl(
                "config",
                "view",
                "--minify",
                "-o",
                "jsonpath={.clusters[0].cluster.server}",
            )
            if not re.fullmatch(r"https://127\.0\.0\.1:[0-9]+", endpoint):
                raise RuntimeError("Expected a loopback kind API")
            cluster.isolated = True
            cluster.install(image)
            yield cluster
        except (AssertionError, RuntimeError, subprocess.SubprocessError, KeyError):
            if cluster.isolated and cluster.config.is_file():
                cluster.diagnostics()
            raise
        finally:
            cluster.command(
                "kind",
                "delete",
                "cluster",
                "--name",
                cluster.name,
                "--kubeconfig",
                str(cluster.config),
            )
            if not image:
                subprocess.run(
                    [ENGINE, "image", "rm", f"{IMAGE}:{cluster.name}"],
                    check=False,
                    stdout=subprocess.DEVNULL,
                )
