#!/usr/bin/env bash
# Usage: tools/bin/card-gate.sh -p PACKAGE [-p PACKAGE ...] [--base REF] [--max-added-loc N] [--fast]
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
PKGS=()
BASE_REF=HEAD
MAX_ADDED_LOC=1800
MAX_FILE_LOC=480
FAST_MODE=0
usage() { sed -n '2p' tools/bin/card-gate.sh >&2; }

while (( $# )); do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --fast) FAST_MODE=1; shift ;;
    -p|--base|--max-added-loc)
      [[ $# -ge 2 && -n "$2" && "$2" != -* ]] || { usage; exit 2; }
      case "$1" in
        -p) [[ "$2" =~ ^[a-zA-Z0-9_-]+$ ]] || { usage; exit 2; }; PKGS+=(-p "$2") ;;
        --base) BASE_REF="$2" ;;
        --max-added-loc) MAX_ADDED_LOC="$2" ;;
      esac
      shift 2 ;;
    *) usage; exit 2 ;;
  esac
done
(( ${#PKGS[@]} )) && [[ "$MAX_ADDED_LOC" =~ ^(0|[1-9][0-9]*)$ ]] || { usage; exit 2; }
BASE_SHA=$(git rev-parse --verify --end-of-options "${BASE_REF}^{commit}")
source tools/build-cache-lock.sh

# Use NUL-delimited paths, including new files before the first git add.
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
git ls-files --others --exclude-standard -z > "$scratch/untracked"
git diff --name-only --diff-filter=ACMRT -z "$BASE_SHA" -- > "$scratch/changed"
cat "$scratch/untracked" >> "$scratch/changed"
git diff --name-only --no-renames --diff-filter=A -z "$BASE_SHA" -- > "$scratch/new"
cat "$scratch/untracked" >> "$scratch/new"

while IFS= read -r -d '' path; do
  case "$path" in
    *.rs|*.sql|*.php)
      lines=$(awk 'END {print NR}' < "$path")
      if (( lines > MAX_FILE_LOC )); then
        echo "FAIL: $path has $lines lines (limit $MAX_FILE_LOC)" >&2; exit 1
      fi ;;
  esac
done < "$scratch/new"

TRACKED_ADDED=$(git diff --numstat --find-renames "$BASE_SHA" -- '*.rs' |
  awk -F '\t' '$1 !~ /^[0-9]+$/ {exit 1} {s += $1} END {print s+0}')
TOTAL_ADDED=$TRACKED_ADDED
while IFS= read -r -d '' path; do
  if [[ "$path" == *.rs ]]; then
    lines=$(awk 'END {print NR}' < "$path")
    TOTAL_ADDED=$(( TOTAL_ADDED + lines ))
  fi
done < "$scratch/untracked"
echo "Added Rust LOC = $TOTAL_ADDED / $MAX_ADDED_LOC"
if (( TOTAL_ADDED > MAX_ADDED_LOC )); then
  echo "FAIL: added Rust LOC exceeds budget" >&2; exit 1
fi

if command -v jscpd >/dev/null 2>&1; then
  jscpd --changed --fail-on-new-clones 0 -r ai .
fi
cargo fmt --all -- --check
if (( FAST_MODE )); then
  cargo check --locked "${PKGS[@]}" --all-targets
  cargo run --locked --quiet -p billium-ci -- lint --stdin0 < "$scratch/changed"
  python3 tools/bin/check-contract-reference.py
  cargo test --locked "${PKGS[@]}" --lib
else
  cargo clippy --locked "${PKGS[@]}" --all-targets -- -D warnings
  cargo run --locked --quiet -p billium-ci -- lint --stdin0 < "$scratch/changed"
  python3 tools/bin/check-contract-reference.py
  cargo test --locked "${PKGS[@]}"
fi

# Include removed or renamed bridge paths when deciding whether PHP checks apply.
bridge=bridges/billium-laravel
git diff --name-only --no-renames -z "$BASE_SHA" -- "$bridge/" > "$scratch/bridge"
git ls-files --others --exclude-standard -z -- "$bridge/" >> "$scratch/bridge"
if [[ -s "$scratch/bridge" ]]; then
  (cd "$bridge" && vendor/bin/phpstan analyse && vendor/bin/phpunit)
fi
echo "CARD GATE PASSED (${PKGS[*]})"
