#!/usr/bin/env python3
"""Static provider-agnosticism gate for Suyori Kubernetes operator.

Enforces zero hardcoded provider names, concrete plugin IDs, /plugins/ routes,
or non-project external HTTP URLs in production code, manifests, and examples.
"""

from __future__ import annotations

import pathlib
import re
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_TARGETS = ("src", "config", "examples", "Dockerfile")
TEXT_EXTENSIONS = {".rs", ".yaml", ".yml", ".json", ".toml"}

PROVIDER_NAMES = (
    "anilist",
    "myanimelist",
    "simkl",
    "trakt",
    "tmdb",
    "themoviedb",
    "tvdb",
    "thetvdb",
    "anidb",
    "newznab",
    "torznab",
    "prowlarr",
    "opensubtitles",
    "aniskip",
    "discord",
    "kitsu",
    "imdb",
    "fanart",
    "jellyfin",
    "plex",
    "webdav",
)

PLUGIN_ID_RE = re.compile(
    r"\b(?:library|metadata|catalog|recommendation|source|indexer|intel|"
    r"enrichment|subtitles|presence|notify|identity|mapping|storage)_[a-z][a-z0-9_]*\b",
    re.IGNORECASE,
)
PROVIDER_RE = re.compile(
    rf"(?<![a-z0-9])({'|'.join(PROVIDER_NAMES)})(?![a-z0-9])",
    re.IGNORECASE,
)
PLUGIN_ROUTE_RE = re.compile(r"/plugins/[a-z0-9_-]+", re.IGNORECASE)
URL_RE = re.compile(r"https?://[^\s\"'`,)<>\\]+", re.IGNORECASE)

ALLOWED_SCHEMA_IDENTIFIERS = {
    "library_sync",
    "presence_store",
    "catalog_files",
    "catalog_crd",
    "catalog_ref",
    "catalog_bundle_schema_json",
    "catalog_validator",
    "indexer_budgets",
    "storage_path",
}

ALLOWED_URL_PREFIXES = (
    "http://...",
    "https://...",
    "http://127.0.0.1",
    "http://localhost",
    "http://suyori-",
    "https://github.com/suyori-project/",
    "https://contracts.suyori.io/",
    "https://media.example.org",
    "https://id.example.org",
)


def scan_text(rel_path: str, content: str) -> list[str]:
    findings: list[str] = []
    for line_no, line in enumerate(content.splitlines(), start=1):
        for match in PROVIDER_RE.finditer(line):
            findings.append(
                f"{rel_path}:{line_no} [hardcoded-provider-name] {match.group(0)}"
            )
        for match in PLUGIN_ID_RE.finditer(line):
            ident = match.group(0)
            if ident.lower() in ALLOWED_SCHEMA_IDENTIFIERS:
                continue
            findings.append(f"{rel_path}:{line_no} [hardcoded-plugin-id] {ident}")
        for match in PLUGIN_ROUTE_RE.finditer(line):
            findings.append(
                f"{rel_path}:{line_no} [hardcoded-plugin-route] {match.group(0)}"
            )
        for match in URL_RE.finditer(line):
            url = match.group(0)
            if any(url.startswith(prefix) for prefix in ALLOWED_URL_PREFIXES):
                continue
            findings.append(f"{rel_path}:{line_no} [external-http-url] {url}")
    return findings


def iter_target_files(root: pathlib.Path, targets: tuple[str, ...]) -> list[pathlib.Path]:
    files: list[pathlib.Path] = []
    for target in targets:
        target_path = root / target
        if not target_path.exists():
            continue
        if target_path.is_file():
            files.append(target_path)
            continue
        for candidate in sorted(target_path.rglob("*")):
            if not candidate.is_file():
                continue
            if candidate.name == "Dockerfile" or candidate.suffix in TEXT_EXTENSIONS:
                files.append(candidate)
    return files


def self_test() -> None:
    sample_name = "Ani" + "List"
    sample_provider = "metadata_" + "anilist"
    sample_route = "/plugins/" + "source_http"
    sample_url = "https://" + "cdn.provider.invalid/video.mkv"
    bad = "\n".join(
        [
            f'let n = "{sample_name}";',
            f'let p = "{sample_provider}";',
            f'let r = "{sample_route}";',
            f'let u = "{sample_url}";',
        ]
    )
    findings = scan_text("synthetic.rs", bad)
    rules = {f.split("[", 1)[1].split("]", 1)[0] for f in findings}
    expected = {
        "hardcoded-provider-name",
        "hardcoded-plugin-id",
        "hardcoded-plugin-route",
        "external-http-url",
    }
    missing = expected - rules
    if missing:
        raise AssertionError(f"Self-test failed; missing rules: {sorted(missing)}")

    clean = "\n".join(
        [
            'let ep = "http://suyori-example-media-relay:8081/media";',
            'let schema = "https://contracts.suyori.io/schemas/v1/config.schema.json";',
            'let local = "http://127.0.0.1:8080/healthz";',
        ]
    )
    clean_findings = scan_text("clean.rs", clean)
    if clean_findings:
        raise AssertionError(f"Self-test failed; unexpected findings: {clean_findings}")


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        self_test()
        print("Provider-agnosticism self-test passed.")
        return 0

    files = iter_target_files(REPO_ROOT, DEFAULT_TARGETS)
    findings: list[str] = []
    for file_path in files:
        rel = file_path.relative_to(REPO_ROOT).as_posix()
        content = file_path.read_text(encoding="utf-8")
        findings.extend(scan_text(rel, content))

    if findings:
        print(
            f"Provider-agnosticism check failed ({len(findings)} violation(s) across {len(files)} files):",
            file=sys.stderr,
        )
        for item in findings:
            print(f"  {item}", file=sys.stderr)
        return 1

    print(
        f"Provider-agnosticism check passed ({len(files)} files scanned, 0 violations)."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
