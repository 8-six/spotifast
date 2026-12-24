#!/usr/bin/env python3
"""Fails when a dependency comes from a source the maintainer does not control.

Crates come from crates.io. A git dependency or a [patch] entry may only name
a repository under https://github.com/crmne/, and adding or changing one needs
the maintainer's approval (CONTRIBUTING.md, "Pull requests"). The one path a
[patch] entry may name is .patched/<name>/, which patches/apply.py prepares
from such a repository, listed in patches/upstream.toml, and the patch files
beside it. This reads every tracked Cargo.toml, Cargo.lock and
.cargo/config.toml, and patches/upstream.toml.
"""

import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from urllib.parse import urlsplit

CRATES_IO = {
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
}
UPSTREAM = "patches/upstream.toml"
MANIFESTS = ("/Cargo.toml", "/Cargo.lock", "/.cargo/config.toml", "/.cargo/config")


def owned(url):
    """True for https://github.com/crmne/<repository> and nothing else."""
    parts = urlsplit(url)
    segments = parts.path.strip("/").removesuffix(".git").split("/")
    return (
        parts.scheme == "https"
        and parts.netloc == "github.com"
        and len(segments) == 2
        and segments[0] == "crmne"
        and segments[1] not in ("", ".", "..")
        and "%" not in parts.path
    )


def git_urls(value, table=()):
    """Yields (table, url) for every git key in a parsed manifest."""
    if isinstance(value, dict):
        for key, item in value.items():
            if key == "git" and isinstance(item, str):
                yield ".".join(table), item
            else:
                yield from git_urls(item, (*table, key))
    elif isinstance(value, list):
        for item in value:
            yield from git_urls(item, table)


def replacements(data):
    """Yields (section, crate, spec) for every [patch] and [replace] entry."""
    for entries in data.get("patch", {}).values():
        for crate, spec in entries.items():
            yield "patch", crate, spec
    for crate, spec in data.get("replace", {}).items():
        yield "replace", crate, spec


def patched(spec, upstreams):
    """True for {path = ".patched/<name>/..."} with <name> in patches/upstream.toml."""
    if not isinstance(spec, dict) or set(spec) != {"path"}:
        return False
    parts = str(spec["path"]).split("/")
    return parts[0] == ".patched" and ".." not in parts and len(parts) > 1 and parts[1] in upstreams


def problems(files):
    """Returns (path, message) for every disallowed source in {path: TOML text}."""
    found = []
    upstreams = tomllib.loads(files.get(UPSTREAM, ""))
    for path, text in sorted(files.items()):
        data = tomllib.loads(text)
        if path == UPSTREAM:
            for name, spec in data.items():
                if not owned(spec.get("url", "")):
                    found.append((path, f"{name} comes from {spec.get('url')}"))
                if not re.fullmatch("[0-9a-f]{40}", spec.get("rev", "")):
                    found.append((path, f"{name} must pin a whole commit id"))
            continue
        if path.endswith("Cargo.lock"):
            for package in data.get("package", []):
                source = package.get("source")
                if source and source not in CRATES_IO and not (source.startswith("git+") and owned(source[4:])):
                    found.append((path, f"{package['name']} comes from {source}"))
            continue
        for table, url in git_urls(data):
            if not owned(url):
                found.append((path, f"{table} points at {url}"))
        for section, crate, spec in replacements(data):
            if not (isinstance(spec, dict) and "git" in spec) and not (path == "Cargo.toml" and patched(spec, upstreams)):
                found.append(
                    (path, f"[{section}] {crate} must name a git repository under https://github.com/crmne/ or .patched/")
                )
        for section in ("source", "registries"):
            if section in data:
                found.append((path, f"[{section}] adds a crate source besides crates.io"))
    return found


def tracked_manifests(root):
    listing = subprocess.run(["git", "ls-files", "-z"], cwd=root, check=True, capture_output=True, text=True).stdout
    paths = [path for path in listing.split("\0") if f"/{path}".endswith(MANIFESTS) or path == UPSTREAM]
    return {path: (root / path).read_text() for path in paths if (root / path).is_file()}


def main():
    found = problems(tracked_manifests(Path(__file__).resolve().parents[2]))
    for path, message in found:
        print(f"::error file={path}::{message}" if os.environ.get("GITHUB_ACTIONS") else f"{path}: {message}")
    if found:
        print(
            "Dependencies come from crates.io or from repositories under https://github.com/crmne/. "
            "Send a dependency fix upstream and ask the maintainer to carry it; see CONTRIBUTING.md."
        )
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
