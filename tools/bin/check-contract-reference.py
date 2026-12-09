#!/usr/bin/env python3
"""Verify the frozen Billium reference offline, optionally comparing its Git objects."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2] / "contracts/reference/billium"


def references(node):
    if isinstance(node, dict):
        if "$ref" in node:
            yield node["$ref"]
        for value in node.values():
            yield from references(value)
    elif isinstance(node, list):
        for item in node:
            yield from references(item)


def check(upstream):
    manifest = json.loads((ROOT / "manifest.json").read_bytes())
    documents = {}
    for path, digest in manifest["sha256"].items():
        raw = (ROOT / path).read_bytes()
        if hashlib.sha256(raw).hexdigest() != digest:
            raise ValueError(f"{path}: SHA-256 mismatch")
        if upstream:
            original = subprocess.check_output(
                ["git", "-C", upstream, "show", f"{manifest['commit']}:{path}"]
            )
            if raw != original:
                raise ValueError(f"{path}: differs from pinned source")
        documents[path] = json.loads(raw)

    schemas = {}
    for path, doc in documents.items():
        if isinstance(doc, dict) and "$id" in doc:
            if doc["$id"] in schemas:
                raise ValueError(f"{path}: duplicate schema ID")
            schemas[doc["$id"]] = doc
    for path, doc in documents.items():
        for ref in references(doc):
            uri, _, pointer = ref.partition("#")
            target = schemas[uri] if uri else doc
            if pointer and not pointer.startswith("/"):
                raise ValueError(f"{path}: unsupported fragment in {ref}")
            for component in pointer.split("/")[1:]:
                key = component.replace("~1", "/").replace("~0", "~")
                target = target[int(key)] if isinstance(target, list) else target[key]
    return len(documents), len(schemas), manifest["commit"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--upstream", type=Path, help="local PHP Billium Git repository")
    try:
        count, schema_count, commit = check(parser.parse_args().upstream)
    except (OSError, ValueError, KeyError, IndexError, subprocess.CalledProcessError) as error:
        sys.exit(f"reference check failed: {error}")
    print(f"OK: {count} files, {schema_count} schema IDs, all references resolved, Billium {commit}")
