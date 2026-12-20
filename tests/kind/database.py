"""Initialize a test-only PostgreSQL server with a unique private CA and file credentials."""

import secrets
import subprocess

from cluster import wait


def initialize(cluster):
    folder = cluster.folder

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=folder, capture_output=True, check=True)

    def mount(name, *files):
        cluster.kubectl(
            "create",
            "secret",
            "generic",
            name,
            *[f"--from-file={folder / f}" for f in files],
        )

    def request(name, subject, *args):
        openssl(
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            f"/CN={subject}",
            "-keyout",
            f"{name}.key",
            *args,
        )

    request(
        "ca",
        "Test Root",
        "-x509",
        "-days",
        "1",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-out",
        "ca.crt",
    )
    request("tls", "postgres-test", "-out", "server.csr")
    (folder / "extensions").write_text(
        "basicConstraints=CA:FALSE\nsubjectAltName=DNS:postgres-test\nextendedKeyUsage=serverAuth\n"
    )
    openssl(
        "x509",
        "-req",
        "-in",
        "server.csr",
        "-CA",
        "ca.crt",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "1",
        "-extfile",
        "extensions",
        "-out",
        "tls.crt",
    )
    password = secrets.token_hex(28)
    (folder / "password").write_text(password)
    (folder / "dsn").write_text(
        f"postgres://postgres:{password}@postgres-test:5432/postgres?sslrootcert=/run/secrets/postgres/ca.crt"
    )
    for name in [
        "session-signing-key",
        "token-kek",
        "backend",
        "signing-key",
        "unreferenced",
    ]:
        (folder / name).write_text(secrets.token_hex(32))
    mount("postgres-server", "tls.crt", "tls.key", "password")
    mount("database", "dsn", "ca.crt", "unreferenced")
    mount("security", "token-kek", "session-signing-key", "unreferenced")
    mount("notification-config", "signing-key", "unreferenced")
    mount("infra-config", "backend", "unreferenced")
    cluster.apply("tests/kind/postgres.yaml")
    wait(
        "PostgreSQL startup",
        lambda: (
            cluster.resource("deployment", "postgres-test")
            .get("status", {})
            .get("availableReplicas")
            == 1
        ),
    )
