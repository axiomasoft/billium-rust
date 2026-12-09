#!/usr/bin/env python3
"""Replay the pinned money vector through the upstream session and comparison code."""
import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

from jsonschema import Draft202012Validator
from referencing.jsonschema import DRAFT202012

ROOT = Path(__file__).resolve().parents[1]
VECTOR_ID = "money/bounds/parse-rub-above-2p53"


def check_source(donor, commit):
    # The executed adapters, runner, specs and fixture must belong to this checkout.
    git = ["git", "--no-optional-locks", "-C", donor]
    head = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
    if head != commit:
        raise ValueError(f"expected Billium {commit}, found {head}")
    subprocess.run([*git, "diff", "--quiet", commit, "--", "conformance", "specs",
                    "packages", "fixtures", "scripts/spec", "composer.lock"], check=True)
    path = Path("fixtures/vectors", VECTOR_ID + ".json")
    original = subprocess.check_output([*git, "show", f"{commit}:{path}"])
    if (ROOT / "conformance/vectors" / (VECTOR_ID + ".json")).read_bytes() != original:
        raise ValueError(f"{VECTOR_ID} differs from its pinned source")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--donor", type=Path, required=True)
    parser.add_argument("--rust-adapter", type=Path, required=True)
    parser.add_argument("--dart", default="dart", help="Dart SDK executable")
    args = parser.parse_args()
    donor = args.donor.resolve()
    pin = json.loads((ROOT / "contracts/reference/billium/manifest.json").read_text())
    check_source(donor, pin["commit"])
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(donor / "conformance/runner"))
    from protocol import Schemas, Session
    from vectors import compare, load_vectors, resolve_golden

    schemas = Schemas(donor / "specs/versions/0.3.0/schema")
    vectors = load_vectors(ROOT / "conformance/vectors", schemas)
    vector, = [v for v in vectors if v.id == VECTOR_ID]
    if vector.problem:
        raise ValueError(vector.problem)
    # The pinned protocol enumerates php/dart. Extend only the profile enum
    # used in ready/config validation. Validate the original fixture as shipped.
    vector_schema = json.loads(json.dumps(schemas.vector.schema))
    vector_schema["$defs"]["profile"]["enum"].append("rust")
    registry = schemas.registry.with_resource(vector_schema["$id"],
                                              DRAFT202012.create_resource(vector_schema))
    schemas.message = Draft202012Validator(schemas.message.schema, registry=registry)
    config = json.loads((donor / "conformance/adapters.json").read_text())
    # Direct VM invocation uses the installed package config without running pub
    # resolution or updating generated metadata in the read-only checkout.
    dart_config = "conformance/adapters/dart/.dart_tool/package_config.json"
    commands = {
        "php": config["php"]["cmd"],
        "dart": [args.dart, f"--packages={dart_config}", config["dart"]["cmd"][-1]],
        "rust": [str(args.rust_adapter.resolve())],
    }
    doc = vector.document
    expected = resolve_golden(doc["expect"], donor / "fixtures/golden")
    for profile, command in commands.items():
        session = Session(command, donor, profile, schemas, timeout=5)
        try:
            ready = session.start()
            if ready["spec_rev"] != pin["specRevision"]:
                raise ValueError(f"{profile}: unexpected spec revision {ready['spec_rev']}")
            if any(step["op"] not in ready["ops"] for step in doc["script"]):
                raise ValueError(f"{profile}: required money operation missing")
            outputs = session.run(vector.id, doc["given"], doc["script"])
            difference = compare(expected, outputs)
            if difference:
                raise ValueError(f"{profile}: {difference}")
            problem = session.stop()
            if problem:
                raise RuntimeError(f"{profile}: {problem}")
        finally:
            session.kill()
        evidence = json.dumps(outputs, sort_keys=True, separators=(",", ":")).encode()
        print(f"{profile} {vector.id} PASS sha256:{hashlib.sha256(evidence).hexdigest()}")


if __name__ == "__main__":
    main()
