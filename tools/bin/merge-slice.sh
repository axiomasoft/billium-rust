#!/usr/bin/env bash
# =============================================================================
# Billium Stage 3 Fast-Forward Merge & Hygiene (`tools/bin/merge-slice.sh`)
# Usage:
#   tools/bin/merge-slice.sh <UNIT> <CANDIDATE_SHA> [--mode PASS-1|PASS-2]
# =============================================================================
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="${BILLIUM_REPO_DIR:-$(cd "$SCRIPT_DIR/../.." && pwd)}"
export BILLIUM_SUPERVISOR_STATE_DIR="${BILLIUM_SUPERVISOR_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/billium-supervisor}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target}"

UNIT="${1:-}"
CANDIDATE_SHA="${2:-}"
if [[ -z "$UNIT" || -z "$CANDIDATE_SHA" ]]; then
  echo "Usage: tools/bin/merge-slice.sh <UNIT> <CANDIDATE_SHA> [--mode PASS-1|PASS-2]" >&2
  exit 2
fi
shift 2

MODE="PASS-1"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode) MODE="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

WT_DIR="$BILLIUM_SUPERVISOR_STATE_DIR/worktrees/$UNIT"
BRANCH="slice/$UNIT"

# 1. Fast-forward merge into main & update PROGRESS.md
git -C "$REPO_DIR" merge --ff-only "$CANDIDATE_SHA" >/dev/null
python3 "$REPO_DIR/plan/supervisor.py" mark-done "$UNIT" "$CANDIDATE_SHA" --mode "$MODE" >/dev/null
if ! git -C "$REPO_DIR" diff --quiet -- PROGRESS.md; then
  git -C "$REPO_DIR" add PROGRESS.md
  git -C "$REPO_DIR" commit -m "chore(progress): mark $UNIT $MODE" >/dev/null
fi

# 2. Remove temporary worktree & slice branch
if [[ -e "$WT_DIR" ]]; then
  git -C "$REPO_DIR" worktree remove --force "$WT_DIR" 2>/dev/null || rm -rf "$WT_DIR"
fi
git -C "$REPO_DIR" branch -D "$BRANCH" 2>/dev/null || true

# 3. Clean leaked billium PG containers & dangling volumes (best-effort)
DOCKER_CLEAN="skipped"
if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
  STALE_CIDS=$(docker ps -a --format '{{.ID}} {{.Names}}' | awk '$2 ~ /^billium-/ {print $1}' || true)
  if [[ -n "$STALE_CIDS" ]]; then
    # shellcheck disable=SC2086
    docker rm -f $STALE_CIDS >/dev/null 2>&1 || true
  fi
  docker volume prune -f >/dev/null 2>&1 || true
  DOCKER_CLEAN="ok"
fi

# 4. Prune stale artifacts > 120 min in shared CARGO_TARGET_DIR under exclusive lock
LOCK_FILE="${BILLIUM_BUILD_LOCK:-$CARGO_TARGET_DIR/.billium-build.lock}"
mkdir -p "$(dirname "$LOCK_FILE")"
(
  flock -x 9
  if [[ -d "$CARGO_TARGET_DIR/debug/deps" ]]; then
    find "$CARGO_TARGET_DIR/debug/deps" -maxdepth 1 -type f -mmin +120 -delete 2>/dev/null || true
  fi
) 9>>"$LOCK_FILE"

NEW_HEAD=$(git -C "$REPO_DIR" rev-parse --short HEAD)
echo "MERGED | UNIT=$UNIT | HEAD=$NEW_HEAD | WT=removed | DOCKER=$DOCKER_CLEAN"
