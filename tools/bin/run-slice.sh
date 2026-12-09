#!/usr/bin/env bash
# =============================================================================
# Billium Fast-Track Slice Runner (`tools/bin/run-slice.sh`)
# Launches a single Codex (gpt-6.2-astra / gpt-6.2-sol) Stage 1 worker in an
# isolated git worktree with shared CARGO_TARGET_DIR, pulse watchdog, and a
# <= 10-line stdout summary so the Neon Low orchestrator keeps fresh context.
#
# Usage:
#   tools/bin/run-slice.sh <UNIT> [--mode PASS-1|PASS-2] \
#     [--model gpt-6.2-astra|gpt-6.2-sol] [--effort high] \
#     [--timeout 3600] [--resume] [--retry-note "reason"]
# =============================================================================
set -euo pipefail
umask 077

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="${BILLIUM_REPO_DIR:-$(cd "$SCRIPT_DIR/../.." && pwd)}"
export BILLIUM_REPO_DIR="$REPO_DIR"
export BILLIUM_SUPERVISOR_STATE_DIR="${BILLIUM_SUPERVISOR_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/billium-supervisor}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target}"

UNIT="${1:-}"
if [[ -z "$UNIT" || "$UNIT" == "-h" || "$UNIT" == "--help" ]]; then
  sed -n '2,12p' "$0"
  exit 0
fi
shift

MODE="PASS-1"
MODEL_OVERRIDE=""
EFFORT="medium"
TIMEOUT_SEC=3600
RESUME=0
RETRY_NOTE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode) MODE="$2"; shift 2 ;;
    --model) MODEL_OVERRIDE="$2"; shift 2 ;;
    --effort) EFFORT="$2"; shift 2 ;;
    --timeout) TIMEOUT_SEC="$2"; shift 2 ;;
    --resume) RESUME=1; shift ;;
    --retry-note) RETRY_NOTE="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "$BILLIUM_SUPERVISOR_STATE_DIR"/{logs,worktrees,receipts} "$CARGO_TARGET_DIR"

# Resolve default model from supervisor.py if not overridden
if [[ -z "$MODEL_OVERRIDE" ]]; then
  MODEL=$(python3 - "$REPO_DIR/plan/supervisor.py" "$UNIT" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("sup", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
print("gpt-6.2-astra" if sys.argv[2] in mod.ASTRA_UNITS else "gpt-6.2-sol")
PY
)
else
  MODEL="$MODEL_OVERRIDE"
fi

BASE_SHA=$(git -C "$REPO_DIR" rev-parse --verify HEAD^{commit})
WT_DIR="$BILLIUM_SUPERVISOR_STATE_DIR/worktrees/$UNIT"
BRANCH="slice/$UNIT"
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
PROMPT_FILE="$BILLIUM_SUPERVISOR_STATE_DIR/logs/${UNIT}-${STAMP}.prompt.md"
RAW_LOG="$BILLIUM_SUPERVISOR_STATE_DIR/logs/${UNIT}-${STAMP}.codex.log"
RECEIPT_FILE="$BILLIUM_SUPERVISOR_STATE_DIR/receipts/${UNIT}-${STAMP}.receipt.txt"

if [[ "$RESUME" -eq 1 && ( -d "$WT_DIR/.git" || -f "$WT_DIR/.git" ) ]]; then
  BASE_SHA=$(git -C "$WT_DIR" merge-base HEAD main 2>/dev/null || echo "$BASE_SHA")
else
  if [[ -e "$WT_DIR" ]]; then
    git -C "$REPO_DIR" worktree remove --force "$WT_DIR" 2>/dev/null || rm -rf "$WT_DIR"
  fi
  git -C "$REPO_DIR" branch -D "$BRANCH" 2>/dev/null || true
  git -C "$REPO_DIR" worktree add -b "$BRANCH" "$WT_DIR" "$BASE_SHA" >/dev/null
fi

python3 "$REPO_DIR/plan/supervisor.py" exec-prompt "$UNIT" --mode "$MODE" --base "$BASE_SHA" > "$PROMPT_FILE"

if [[ "$RESUME" -eq 1 ]]; then
  {
    echo ""
    echo "## RESUME / RETRY DIRECTIVE"
    echo "This worktree ALREADY contains partial work from a prior attempt. Run \`git status\` and \`git diff --stat\` first, preserve valid code, fix the remaining issue, pass the gate, and commit cleanly."
    if [[ -n "$RETRY_NOTE" ]]; then
      echo "Failure/retry context: $RETRY_NOTE"
    fi
  } >> "$PROMPT_FILE"
fi

START_TS=$(date +%s)
rc=0
timeout --signal=TERM --kill-after=30s "${TIMEOUT_SEC}s" \
  codex -a never exec --ephemeral \
    -s danger-full-access \
    -C "$WT_DIR" \
    --add-dir "$REPO_DIR/.git" \
    --add-dir "$CARGO_TARGET_DIR" \
    -m "$MODEL" \
    -c "model_reasoning_effort=\"$EFFORT\"" \
    -o "$RECEIPT_FILE" \
    - < "$PROMPT_FILE" > "$RAW_LOG" 2>&1 || rc=$?

END_TS=$(date +%s)
ELAPSED=$(( END_TS - START_TS ))
CANDIDATE_SHA=$(git -C "$WT_DIR" rev-parse --verify HEAD^{commit})
WT_DIRTY=$(git -C "$WT_DIR" status --porcelain | wc -l | tr -d ' ')
COMMIT_ADV="no"
if [[ "$CANDIDATE_SHA" != "$BASE_SHA" ]]; then
  COMMIT_ADV="yes"
fi

STATUS="DONE"
if [[ "$rc" -ne 0 || "$COMMIT_ADV" != "yes" || "$WT_DIRTY" -ne 0 ]]; then
  STATUS="FAILED"
fi

echo "RUN_SLICE_STATUS: $STATUS | UNIT=$UNIT | MODEL=$MODEL($EFFORT) | MODE=$MODE | EXIT=$rc | ELAPSED=${ELAPSED}s"
echo "BASE_SHA=$BASE_SHA | CANDIDATE_SHA=$CANDIDATE_SHA | COMMIT_ADV=$COMMIT_ADV | DIRTY_FILES=$WT_DIRTY"
echo "WT_DIR=$WT_DIR | LOG=$RAW_LOG | RECEIPT=$RECEIPT_FILE"
if [[ -s "$RECEIPT_FILE" ]]; then
  echo "--- RECEIPT (head -n 10) ---"
  head -n 10 "$RECEIPT_FILE"
else
  echo "--- LOG TAIL (tail -n 10) ---"
  tail -n 10 "$RAW_LOG"
fi

if [[ "$STATUS" != "DONE" ]]; then
  exit 1
fi
