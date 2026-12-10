#!/usr/bin/env bash
# Package groups for the parallel `cargo test` shards in ci.yml.
#   rust-test-shard.sh <shard>   print the `cargo test` package and feature arguments
#   rust-test-shard.sh --check   fail unless every workspace member is in exactly one shard
# domain = pure crates and the gate tools (no Docker), storage = the PG 19 adapter matrices,
# server = the HTTP host, its Laravel cross-runtime tests and the PG fixture itself,
# server-remote = the same host built with the `remote` feature.
set -euo pipefail

declare -A SHARDS=(
  [domain]="billium-core billium-wire billium-ports billium-ledger billium-rating
    billium-usage billium-schedule billium-documents billium-execution billium-collection
    billium-finbridge billium-import billium-platform billium-ci billium-ctx"
  [storage]="billium-store-pg"
  [server]="billium-api billium-server billium-testkit"
)
# Feature shards re-test a package from SHARDS and are not part of the coverage check.
declare -A FEATURE_SHARDS=(
  [server-remote]="-p billium-server --features remote"
)

if [[ "${1:-}" == "--check" ]]; then
  expected=$(cargo metadata --no-deps --format-version 1 --locked | jq -r '.packages[].name' | sort)
  # shellcheck disable=SC2068 # word splitting of the package lists is intended
  listed=$(printf '%s\n' ${SHARDS[@]} | sort)
  if ! diff <(echo "$expected") <(echo "$listed"); then
    echo "::error::test shards must list every workspace member exactly once (< missing from shards, > not a member or duplicated)"
    exit 1
  fi
  echo "test shards cover all $(echo "$expected" | wc -l) workspace members"
  exit 0
fi

shard="${1:?usage: $0 <shard>|--check}"
if [[ -n "${FEATURE_SHARDS[$shard]+x}" ]]; then
  echo "${FEATURE_SHARDS[$shard]}"
  exit 0
fi
if [[ -z "${SHARDS[$shard]+x}" ]]; then
  echo "unknown shard: $shard (expected: ${!SHARDS[*]} ${!FEATURE_SHARDS[*]})" >&2
  exit 2
fi
for package in ${SHARDS[$shard]}; do
  printf -- '-p %s ' "$package"
done
echo
