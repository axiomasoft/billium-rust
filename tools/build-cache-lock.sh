#!/usr/bin/env bash
# Sourced by card-gate.sh. merge-slice.sh takes this same lock exclusively for pruning.
# Keeps a shared flock on the common CARGO_TARGET_DIR until the process exits
# so parallel worktrees never collide with post-merge artifact pruning.
if [[ -n "${CARGO_TARGET_DIR:-}${BILLIUM_SUPERVISOR_STATE_DIR:-}${BILLIUM_BUILD_LOCK:-}" ]]; then
  if [[ -n "${BILLIUM_SUPERVISOR_STATE_DIR:-}" ]]; then
    BILLIUM_SUPERVISOR_STATE_DIR=$(realpath -m -- "$BILLIUM_SUPERVISOR_STATE_DIR")
    export BILLIUM_SUPERVISOR_STATE_DIR
    CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target}
  fi
  if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
    CARGO_TARGET_DIR=$(realpath -m -- "$CARGO_TARGET_DIR")
    export CARGO_TARGET_DIR
  fi
  BILLIUM_BUILD_LOCK=$(realpath -m -- "${BILLIUM_BUILD_LOCK:-$CARGO_TARGET_DIR/.billium-build.lock}")
  export BILLIUM_BUILD_LOCK
  mkdir -p -- "$(dirname -- "$BILLIUM_BUILD_LOCK")"
  exec {billium_gate_lock_fd}>>"$BILLIUM_BUILD_LOCK"
  flock -s "$billium_gate_lock_fd"
fi
