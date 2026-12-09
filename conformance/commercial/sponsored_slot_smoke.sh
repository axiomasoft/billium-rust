#!/usr/bin/env bash
set -euo pipefail

donor=${1:?Pass the read-only PHP Billium checkout path}
dart=${2:-dart}
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd "$here/../.."
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

mkdir "$scratch/generated"
for file in capabilities_negotiator.dart problem_exception.dart generated/problem_codes.g.dart; do
    git -C "$donor" show "a3910f4:packages/contracts-dart/lib/src/$file" > "$scratch/$file"
done
cp "$here/negotiate_token_overage.dart" "$scratch/"
BILLIUM_COMMERCIAL_CAPABILITIES_OUTPUT="$scratch/capabilities.json" \
    cargo test --locked -p billium-store-pg --test sponsored_slot_smoke -- --nocapture
"$dart" "$scratch/negotiate_token_overage.dart" "$scratch/capabilities.json"
