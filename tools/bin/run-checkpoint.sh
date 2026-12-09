#!/usr/bin/env bash
# =============================================================================
# Billium Lightweight Checkpoint / Final Audit Runner (`tools/bin/run-checkpoint.sh`)
# Runs a cross-family read-only audit (Gemini 4 Carbon Medium by default) at:
#   - cp1   (after P1.4 — Foundation Audit, ~5-10 min)
#   - cp2   (after P2.4b — M1-Core Audit, ~5-10 min)
#   - final (after P8.3 — Full Deep Review & PASS-2 Hardening Plan)
#
# Usage:
#   tools/bin/run-checkpoint.sh <cp1|cp2|final> [--model gemini-4-carbon-medium]
# =============================================================================
set -euo pipefail
umask 077

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="${BILLIUM_REPO_DIR:-$(cd "$SCRIPT_DIR/../.." && pwd)}"
export BILLIUM_SUPERVISOR_STATE_DIR="${BILLIUM_SUPERVISOR_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/billium-supervisor}"

STAGE="${1:-}"
if [[ "$STAGE" != "cp1" && "$STAGE" != "cp2" && "$STAGE" != "final" ]]; then
  echo "Usage: tools/bin/run-checkpoint.sh <cp1|cp2|final> [--model gemini-4-carbon-medium]" >&2
  exit 2
fi
shift

MODEL="gemini-4-carbon-medium"
EFFORT="medium"
TIMEOUT="1200s"
if [[ "$STAGE" == "final" ]]; then
  EFFORT="high"
  TIMEOUT="2400s"
fi

while [[ $# -gt 0 ]]; do
  case "$1" in
    --model) MODEL="$2"; shift 2 ;;
    --effort) EFFORT="$2"; shift 2 ;;
    --timeout) TIMEOUT="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 2 ;;
  esac
done

mkdir -p "$BILLIUM_SUPERVISOR_STATE_DIR/reviews"
HEAD_SHA=$(git -C "$REPO_DIR" rev-parse --verify HEAD^{commit})
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
PROMPT_FILE="$BILLIUM_SUPERVISOR_STATE_DIR/reviews/${STAGE}-${STAMP}.prompt.md"
REPORT_FILE="$BILLIUM_SUPERVISOR_STATE_DIR/reviews/${STAGE}-${STAMP}.report.md"

python3 "$REPO_DIR/plan/supervisor.py" checkpoint-prompt "$STAGE" > "$PROMPT_FILE"

PROMPT_TEXT=$(cat "$PROMPT_FILE")
rc=0
(
  cd "$REPO_DIR"
  agy --model "$MODEL" --effort "$EFFORT" --mode plan --sandbox \
    --print-timeout "$TIMEOUT" --output-format text --print "$PROMPT_TEXT" \
    > "$REPORT_FILE" 2>&1
) || rc=$?

if [[ "$rc" -eq 0 ]] && grep -qE 'VERDICT:[[:space:]]*GREEN' "$REPORT_FILE"; then
  printf '%s %s\n' "$HEAD_SHA" "$REPORT_FILE" > "$BILLIUM_SUPERVISOR_STATE_DIR/reviews/${STAGE}.green"
fi

echo "CHECKPOINT_STATUS: STAGE=$STAGE | HEAD=${HEAD_SHA:0:12} | MODEL=$MODEL($EFFORT) | EXIT=$rc | REPORT=$REPORT_FILE"
head -n 25 "$REPORT_FILE"
exit "$rc"
