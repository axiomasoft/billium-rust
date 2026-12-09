#!/usr/bin/env bash
# Exercise the real gate and Clippy in a dependency-free temporary checkout.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cd "$scratch"
mkdir -p src tools/bin
cp "$root/tools/bin/card-gate.sh" tools/bin/
cp "$root/tools/build-cache-lock.sh" tools/
export CARGO_TARGET_DIR="$scratch/target"
export BILLIUM_BUILD_LOCK="$scratch/build.lock"
cat > Cargo.toml <<'TOML'
[package]
name = "gate-sample"
version = "0.1.0"
edition = "2024"
TOML
echo 'pub fn value() -> bool { true }' > src/lib.rs
cargo generate-lockfile --offline
git init -q
git add Cargo.toml Cargo.lock src tools
git -c user.name=fixture -c user.email=fixture@localhost -c commit.gpgsign=false commit -qm baseline

expect_exit() {
    local expected=$1 message=$2 status=0
    shift 2
    tools/bin/card-gate.sh "$@" >gate.log 2>&1 || status=$?
    if [[ $status != "$expected" ]] || ! grep -Fq -- "$message" gate.log; then
        cat gate.log >&2
        exit 1
    fi
}
expect_exit 2 'Usage: tools/bin/card-gate.sh'
echo 'pub const EXTRA: bool = true;' >> src/lib.rs
expect_exit 1 'added Rust LOC exceeds budget' -p gate-sample --max-added-loc 0
cat > src/lib.rs <<'RUST'
pub fn value(input: bool) -> bool {
    if input { true } else { false }
}
RUST
cargo fmt --all
expect_exit 101 'clippy::needless_bool' -p gate-sample
