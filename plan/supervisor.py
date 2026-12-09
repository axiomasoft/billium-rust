#!/usr/bin/env python3
"""Billium Fast-Track Supervisor Helper.

Provides deterministic, zero-token-overhead helpers for the ultra-thin
Gemini 4 Neon (Low) orchestrator:
  - preflight: verify host tools, repo HEADs, and pinned reference contracts
  - next: inspect PROGRESS.md + 31-card DAG and list ready units & checkpoints
  - exec-prompt <UNIT>: emit pinned, self-contained Stage 1 prompt for Codex (Astra/Sol)
  - checkpoint-prompt <cp1|cp2|final>: emit read-only audit / final review prompt
  - scout-prompt <UNIT>: optional recovery-only context scout prompt
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

PLAN = Path(__file__).resolve().parent
REPO = Path(os.environ.get("BILLIUM_REPO_DIR", PLAN.parent)).resolve()
PHP_BILLIUM = Path(
    os.environ.get("BILLIUM_PHP_UPSTREAM_DIR", REPO.parent / "billium")
).resolve()
AIFINA_REPO = Path(
    os.environ.get("AIFINA_REPO_DIR", REPO.parent.parent / "aifina")
).resolve()

PINNED_PHP_COMMIT = "a3910f4407d253e0277cb75ee8fb3abe20a08654"

# Fast-Track v3.1 Executor Split (100% ChatGPT 6.2: Astra High for core/protocols, Sol High for vertical/bridge)
ASTRA_UNITS = {
    "P0.1", "P0.2", "P0.3a", "P0.3b", "P0.4a", "P0.4b",
    "P1.1", "P1.2",
    "P2.1a", "P2.1b", "P2.2", "P2.3", "P2.4a",
    "P5.1a", "P5.1b", "P5.2a", "P5.2b",
    "P6.1a", "P6.1b", "P6.2", "P6.3",
    "P8.1a", "P8.1b",
}


def git_head(repo_path: Path) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo_path), "rev-parse", "--verify", "HEAD^{commit}"],
        text=True,
    ).strip()


def git_dirty(repo_path: Path) -> bool:
    out = subprocess.check_output(
        ["git", "-C", str(repo_path), "status", "--porcelain"],
        text=True,
    )
    return bool(out.strip())


def load_cards() -> dict[str, dict]:
    cards: dict[str, dict] = {}
    for card_path in sorted((PLAN / "phases").rglob("P[0-9]*.md")):
        text = card_path.read_text(encoding="utf-8")
        m_id = re.search(r"\|\s*Task ID / Phase\s*\|\s*(P\d+\.\d+)\s*/\s*(\d+)", text)
        if not m_id:
            continue
        tid, phase = m_id.group(1), m_id.group(2)
        deps_line = re.search(r"\|\s*Dependencies\s*\|\s*(.+?)\s*\|", text).group(1)
        deps = re.findall(r"P\d+\.\d+", deps_line)
        profile = re.search(r"\|\s*Execution Profile\s*\|\s*(.+?)\s*\|", text).group(1).strip()

        slices = []
        for sm in re.finditer(
            r"^\|\s*([a-c]|P\d+\.\d+)\s*\|\s*(SINGLE|\d+)\s*\|\s*(.+?)\s*\|\s*(.+?)\s*\|\s*(\d+)\s*\|\s*(.+?)\s*\|\s*`([^`]+)`\s*\|$",
            text,
            flags=re.M,
        ):
            s_tok, pattern, executor, reviewer, max_loc, scope, gate_cmd = sm.groups()
            unit_id = tid if s_tok == tid else f"{tid}{s_tok}"
            slice_id = None if s_tok == tid else s_tok
            model = "gpt-6.2-astra" if unit_id in ASTRA_UNITS else "gpt-6.2-sol"
            effort = "medium"
            slices.append(
                {
                    "unit": unit_id,
                    "slice": slice_id,
                    "pattern": pattern,
                    "model": model,
                    "effort": effort,
                    "max_added_loc": int(max_loc),
                    "scope": [x.strip() for x in scope.split(",") if x.strip()],
                    "gate_cmd": gate_cmd.strip(),
                }
            )

        cards[tid] = {
            "task_id": tid,
            "phase": phase,
            "path": card_path,
            "rel_path": str(card_path.relative_to(REPO)),
            "deps": deps,
            "profile": profile,
            "slices": slices,
        }
    return cards


def load_progress() -> dict[str, dict]:
    prog_path = REPO / "PROGRESS.md"
    status_map: dict[str, dict] = {}
    if not prog_path.exists():
        return status_map
    for line in prog_path.read_text(encoding="utf-8").splitlines():
        m = re.match(
            r"^\|\s*(P\d+\.\d+[a-c]?)\s*\|\s*[^|]+\|\s*([^|]+)\|\s*([^|]+)\|\s*([^|]+)\|\s*([^|]+)\|$",
            line,
        )
        if m:
            unit, profile, status, pass_badge, evidence = [x.strip() for x in m.groups()]
            status_map[unit] = {
                "profile": profile,
                "status": status,
                "pass": pass_badge,
                "evidence": evidence,
            }
    return status_map


def is_unit_done(row: dict | None, mode: str = "PASS-1") -> bool:
    if not row:
        return False
    st = row.get("status", "").upper()
    pb = row.get("pass", "").upper()
    if mode == "PASS-2":
        return "DONE" in st and "PASS-2" in pb
    return any(tok in st for tok in ("DONE", "PASS-1", "APPROVED", "MERGED")) or "PASS-1" in pb or "PASS-2" in pb


def find_unit(cards: dict[str, dict], unit: str) -> tuple[dict, dict]:
    m = re.fullmatch(r"(P\d+\.\d+)([a-c])?", unit)
    if not m:
        raise ValueError(f"Unknown unit id: {unit}")
    base_id = m.group(1)
    if base_id not in cards:
        raise ValueError(f"Card not found for {base_id}")
    card = cards[base_id]
    for sl in card["slices"]:
        if sl["unit"] == unit:
            return card, sl
    raise ValueError(f"Slice {unit} not found in {card['rel_path']}")


def cmd_preflight() -> int:
    required_tools = ("git", "rg", "codex", "agy", "cargo", "rustc", "python3", "php", "composer", "docker", "flock")
    optional_tools = ("dart", "bwrap", "jscpd")
    tools = {t: shutil.which(t) for t in required_tools}
    opt = {t: shutil.which(t) for t in optional_tools}

    repos = {}
    for label, path in (("billium_rust", REPO), ("php_billium", PHP_BILLIUM), ("aifina", AIFINA_REPO)):
        if path.exists():
            try:
                repos[label] = {
                    "path": str(path),
                    "head": git_head(path),
                    "dirty": git_dirty(path),
                }
            except subprocess.CalledProcessError as exc:
                repos[label] = {"path": str(path), "error": str(exc)}
        else:
            repos[label] = {"path": str(path), "error": "missing"}

    php_pin_ok = repos.get("php_billium", {}).get("head") == PINNED_PHP_COMMIT
    contract_cmd = ["python3", str(REPO / "tools/bin/check-contract-reference.py")]
    if PHP_BILLIUM.exists():
        contract_cmd += ["--upstream", str(PHP_BILLIUM)]
    contract_proc = subprocess.run(contract_cmd, capture_output=True, text=True)

    payload = {
        "mode": "FAST_TRACK_V3_1 (Astra+Sol, 0 per-card review, 2 checkpoints + final review)",
        "tools_required": tools,
        "tools_optional": opt,
        "repos": repos,
        "php_pin_matches_a3910f4": php_pin_ok,
        "contract_reference_ok": contract_proc.returncode == 0,
        "contract_reference_msg": (contract_proc.stdout or contract_proc.stderr).strip(),
        "state_dir_default": os.environ.get(
            "BILLIUM_SUPERVISOR_STATE_DIR",
            str(Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "billium-supervisor"),
        ),
    }
    print(json.dumps(payload, ensure_ascii=False, indent=2))
    missing_req = [k for k, v in tools.items() if not v]
    if missing_req or contract_proc.returncode != 0 or "error" in repos.get("billium_rust", {}):
        return 1
    return 0


def cmd_next(profile_filter: str, mode: str) -> int:
    cards = load_cards()
    progress = load_progress()

    def card_done(tid: str) -> bool:
        return all(is_unit_done(progress.get(sl["unit"]), mode) for sl in cards[tid]["slices"])

    ready_units = []
    done_units = 0
    total_units = 0
    for tid in sorted(cards):
        card = cards[tid]
        if profile_filter == "m1-core" and card["profile"] != "M1-Core":
            continue
        for sl in card["slices"]:
            total_units += 1
            if is_unit_done(progress.get(sl["unit"]), mode):
                done_units += 1

        if card_done(tid):
            continue
        if not all(card_done(dep) for dep in card["deps"]):
            continue
        # First incomplete slice in this card (slices inside a card are strictly sequential a -> b)
        for sl in card["slices"]:
            if not is_unit_done(progress.get(sl["unit"]), mode):
                ready_units.append(
                    {
                        "unit": sl["unit"],
                        "card": tid,
                        "phase": card["phase"],
                        "profile": card["profile"],
                        "rel_path": card["rel_path"],
                        "model": sl["model"],
                        "effort": sl["effort"],
                        "max_added_loc": sl["max_added_loc"],
                        "scope": sl["scope"],
                        "gate_cmd": sl["gate_cmd"],
                    }
                )
                break

    # Determine lightweight checkpoint markers (skip if already recorded GREEN in state dir)
    state_dir = Path(
        os.environ.get(
            "BILLIUM_SUPERVISOR_STATE_DIR",
            str(Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "billium-supervisor"),
        )
    )
    cp1_green = (state_dir / "reviews" / "cp1.green").exists()
    cp2_green = (state_dir / "reviews" / "cp2.green").exists()
    cp1_due = card_done("P1.4") and not card_done("P2.1") and not cp1_green
    cp2_due = card_done("P2.4") and not any(
        card_done(x) for x in ("P3.1", "P3.2", "P4.1", "P5.1", "P6.1")
    ) and not cp2_green
    final_due = done_units == total_units and total_units > 0

    out = {
        "mode": mode,
        "profile": profile_filter,
        "repo_head": git_head(REPO),
        "progress": f"{done_units}/{total_units}",
        "recommended_next": ready_units[0] if ready_units else None,
        "all_ready_units": ready_units,
        "checkpoint_hint": (
            "FINAL_DEEP_REVIEW_AND_PASS2"
            if final_due
            else ("CHECKPOINT_2_M1_CORE" if cp2_due else ("CHECKPOINT_1_FOUNDATION" if cp1_due else None))
        ),
    }
    print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


def live_repo_inventory() -> str:
    proc = subprocess.run(
        ["git", "-C", str(REPO), "ls-files", "Cargo.toml", "crates/", "migrations/", "bridges/", "tools/", "architecture/generated/"],
        capture_output=True,
        text=True,
    )
    files = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    if not files:
        return "(no Rust/migration/bridge files committed yet)"
    if len(files) > 80:
        return "\n".join(files[:80]) + f"\n... (+{len(files) - 80} more files; run `git ls-files` or `billium-ctx`)"
    return "\n".join(files)


def cmd_exec_prompt(unit: str, mode: str, base_override: str | None) -> int:
    cards = load_cards()
    card, sl = find_unit(cards, unit)
    raw = card["path"].read_bytes()
    source = raw.decode("utf-8")
    base_sha = base_override or git_head(REPO)
    card_sha = hashlib.sha256(raw).hexdigest()
    slice_label = sl["slice"] or "SINGLE"
    ast_exists = (REPO / "architecture/generated/ast-facts.json").exists()

    lines = [
        f"Skill: .agents/skills/billium-rust-executor/SKILL.md (FIRST LINE of your final output MUST be: `Skill invoked: billium-rust-executor`)",
        "",
        f"# Stage 1 Fast-Track Execution — {unit} (Slice: {slice_label}, Mode: {mode})",
        f"- **Repository:** `{REPO}` (isolated git worktree from `BASE_SHA={base_sha}`)",
        f"- **Plan Card:** `{card['rel_path']}` (`card_sha256={card_sha}`)",
        f"- **Executor Assignment:** `codex/{sl['model']} ({sl['effort']})`",
        f"- **Donor Repos (READ-ONLY, NEVER MODIFY):**",
        f"  - PHP/Dart Billium (`{PINNED_PHP_COMMIT[:7]}`): `{PHP_BILLIUM}`",
        f"  - AiFina 2.0 Rust Core: `{AIFINA_REPO}` (crates in `{AIFINA_REPO}/crates/aifina-rs/crates/`)",
        f"- **Required Gate Command:** `{sl['gate_cmd']}{' --fast' if mode == 'PASS-1' else ''}` (`--base {base_sha}`)",
        "",
        "## Fast-Track Execution Rules (STRICT)",
        f"1. **EXECUTION_MODE={mode}:** "
        + (
            "Implement a REAL, compiling, L0-compliant working slice covering `§6-PASS1` (real types, ports, PG 19 DDL + Paired FORCE RLS, real production wiring, fast `< 5s` smoke/unit tests). Park heavy PG 19 restart/concurrency torture matrices and `§6-PASS2` edge cases into `TECH_DEBT.md` with tag `[PASS-2]` (`<UNIT>`, `file:line`, scope) — they will be hardened at the end. **Speed Discipline:** batch all file writes before compiling; avoid repeated `cargo` loops (aim for <= 3 cargo runs total: 1× `cargo check`, 1× targeted `--test <new_smoke>` for this slice only, 1× `card-gate.sh ... --fast`); do NOT regenerate `architecture/generated/ast-facts.json` per-slice (refreshed at checkpoints)."
            if mode == "PASS-1"
            else "Implement FULL `§6` (`§6-PASS1` + `§6-PASS2`), close `[PASS-2]` entries for this unit in `TECH_DEBT.md`, and run targeted PG 19 / golden vector suites for this scope only (do NOT run full `--workspace` tests; aim for <= 3 cargo runs; full workspace gate runs at the end)."
        ),
        "2. **Reuse First (Port Don't Reinvent):** Read the exact donor paths listed in `§1` / `§2` from PHP Billium and AiFina directly. Reuse workspace primitives from `plan/specs/09-clean-hexagonal-and-shared-primitives.md` (§2)"
        + (" and `architecture/generated/ast-facts.json` (`cargo run -p billium-ctx -- locate|slice`)." if ast_exists else "."),
        "3. **Non-Negotiable L0 Laws (`AGENTS.md` + `plan/00-ARCHITECTURE-BOUNDARY.md`):**",
        "   - ZERO `f32`/`f64`/float in money, rates, usage, or allocation; `i64` minor units + explicit `RoundingMode` + Hamilton allocation.",
        "   - ZERO `todo!()`/`unimplemented!()`/`InMemory` stubs in production constructors/wiring.",
        "   - ZERO GL account codes (`62.01`, `debitAccount`, `creditAccount`, `rsbuAccount`); ZERO shared DB with AiFina.",
        "   - ZERO business logic / money math / direct SQL in `bridges/billium-laravel` (`PHP >=8.4 <8.7`, `Laravel ^13.0`).",
        "   - `#![forbid(unsafe_code)]` in domain crates; 0 `axum`/`sqlx`/`tokio` in `billium-ports`; `jiff 0.2` (`UTC Z`, 0 `chrono`); `serde_json_canonicalizer =0.4.1` (0 `serde_jcs`); PG 19 `TenantTx` + Paired `ENABLE + FORCE RLS TO billium_app`.",
        "   - Every new `.rs`/`.sql`/`.php` file `<= 450 LOC` (hard cap `480 LOC`). Clean domain names (0 `p02_`/`r2_` prefixes; never `billium_rust` in crate/symbol names). ZERO mutation testing.",
        "4. **Elastic Write Set:** `§2` is your target scope. If compilation/wiring genuinely needs an extra file inside this repo (not in `Forbidden`), edit it and list it in `WRITE_SET_EXPANSION` with a 1-line reason.",
        "5. **Commit Gate:** Before finishing, run the exact scoped gate (`tools/bin/card-gate.sh` once created in P0.1, with `--base "
        + base_sha
        + "`) until exit code 0, confirm `git status` has no stray files, and create ONE clean git commit on the worktree branch.",
        "   - Do NOT edit `PROGRESS.md` (the supervisor updates `PROGRESS.md` after merging).",
        "",
        "## Live Workspace Inventory at BASE_SHA",
        "```text",
        live_repo_inventory(),
        "```",
        "",
        "## Card Specification",
        source.strip(),
        "",
        "## Required Final Output (STRICTLY <= 10 lines)",
        "```text",
        "Skill invoked: billium-rust-executor",
        f"STATUS: DONE | FAILED",
        f"UNIT: {unit}",
        "CANDIDATE_SHA: <40-hex-commit-sha>",
        "GATE_EXIT: 0",
        "ADDED_LOC: <rust_loc> / <budget>",
        "PASS2_DEFERRED: <count or none>",
        "WRITE_SET_EXPANSION: <none or comma-separated paths with reason>",
        "NOTES: <1 concise line>",
        "```",
    ]
    print("\n".join(lines))
    return 0


def cmd_checkpoint_prompt(stage: str) -> int:
    head = git_head(REPO)
    if stage == "cp1":
        title = "Checkpoint 1 — Foundation Audit (Post-P1.4, Read-Only)"
        focus = [
            "1. `billium-core` (`--no-default-features`, 0 HTTP/async/DB deps in `cargo tree`), `Money` i64 bounds, `MoneyAllocation::allocate_indexed` (BC-MW-15), RFC 8785 JCS (`serde_json_canonicalizer =0.4.1`), `UTC Z` (`jiff 0.2`), 31 `ProblemCode`s.",
            "2. `billium-ports` (0 `axum`/`sqlx`/`tokio`), `billium-wire` (`Ed25519(JCS)`), `billium-ci` & `tools/bin/card-gate.sh` (L0 lints active, no bypassed checks).",
            "3. `billium-store-pg` & `billium-platform`: 1-RTT `TenantTx` GUC prologue, Paired `ENABLE + FORCE RLS TO billium_app`, atomic root tx committing domain + `cmd_receipt` + outbox + projection hook in ONE ACID tx, 0 `InMemory` stubs in prod wiring.",
        ]
    elif stage == "cp2":
        title = "Checkpoint 2 — M1-Core Audit (Post-P2.4b, Read-Only)"
        focus = [
            "1. `billium-ledger` AR invariants: obligations/invoices/adjustments/credit notes, observation custody (202 parking) & replay idempotency, allocations/reversals/discrepancy conservation of minor units.",
            "2. `billium-api` & `billium-server`: real production wiring from Axum HTTP -> `CommandBus`/`SemanticQuery` -> PG 19 `TenantTx` (0 stubs, 0 `pub serde_json::Value` leaks, `Ed25519(JCS)` + seller scope enforcement).",
            "3. `bridges/billium-laravel`: STRICT 0% business logic, 0% money arithmetic, 0% state machines, 0% direct SQL to `billium_*`, `PHP >=8.4 <8.7` / `Laravel ^13.0`, PHPStan/PHPUnit passing.",
        ]
    elif stage == "final":
        title = "Final Deep Review & PASS-2 Hardening Audit (Post-P8.3, Read-Only)"
        focus = [
            "1. Full `AGENTS.md` L0 & `plan/00-ARCHITECTURE-BOUNDARY.md` compliance across all crates & `bridges/billium-laravel` (0 floats, 0 GL codes, 0 shared DB with AiFina, 0 stubs, Paired `FORCE RLS` on all 153-table mappings).",
            "2. FinBridge parity (`billium-finbridge`): 10 fact types, 3 hashes (`sourceFactRef`, `digest`, `economicContentSha256`) matching `JCS-FINBRIDGE-SOURCE-FACT-REF-009`, Pull/Ack/Wakeup/Air-Gap `.jcs.ndjson`, `billium.reconciliation.subledger_balance.v1`.",
            "3. Enumerate every open `[PASS-2]` entry in `TECH_DEBT.md` and every `§6-PASS2` gap across Phases 00..08, grouped into an actionable prioritized `PASS-2` hardening batch list.",
            "4. Verify full workspace gate: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `python3 tools/bin/check-contract-reference.py`, PHPStan/PHPUnit.",
        ]
    else:
        raise ValueError(f"Unknown checkpoint: {stage} (expected cp1, cp2, final)")

    print(
        "\n".join(
            [
                "Skill: .agents/skills/billium-pragmatic-reviewer/SKILL.md (FIRST LINE: `Skill invoked: billium-pragmatic-reviewer`)",
                "",
                f"# {title}",
                f"- **Repository:** `{REPO}` @ `HEAD={head}` (READ-ONLY audit; do NOT edit files)",
                "- **Goal:** Catch ONLY real architectural/contract defects (BLOCKER/MAJOR) that would cause cascading rework in downstream phases. Do NOT nitpick style.",
                "",
                "## Audit Focus",
                *focus,
                "",
                "## Output Format (Compact, <= 30 lines)",
                "- `VERDICT: GREEN` or `VERDICT: FIX_BEFORE_CONTINUING`",
                "- `BLOCKERS:` exact `file:line`, concrete defect, smallest surgical fix (or `None`)",
                "- `PASS2_ITEMS:` concise list to track in `TECH_DEBT.md` (or `None`)",
            ]
        )
    )
    return 0


def cmd_scout_prompt(unit: str) -> int:
    cards = load_cards()
    card, sl = find_unit(cards, unit)
    raw = card["path"].read_bytes()
    source = raw.decode("utf-8")
    print(f"Stage 0 Recovery Scout / {unit} / read-only. Plan card: {card['rel_path']}")
    print("repo_head", git_head(REPO))
    print("card_sha256", hashlib.sha256(raw).hexdigest())
    print("php_billium", PHP_BILLIUM, git_head(PHP_BILLIUM) if PHP_BILLIUM.exists() else "missing")
    print("aifina", AIFINA_REPO, git_head(AIFINA_REPO) if AIFINA_REPO.exists() else "missing")
    print(
        f"ACTIVE_SLICE: {sl['slice'] or 'SINGLE'}. Return a short Markdown brief (< 3000 tokens) with exact live path:line signatures, donor files to port, and actionable blockers."
    )
    print(source.strip())
    return 0


def cmd_mark_done(unit: str, sha: str, mode: str) -> int:
    prog_path = REPO / "PROGRESS.md"
    lines = prog_path.read_text(encoding="utf-8").splitlines()
    badge = "[PASS-1: CORE]" if mode == "PASS-1" else "[PASS-2: HARDENED]"
    short_sha = sha[:12]
    updated = False
    out_lines = []
    pattern = re.compile(
        rf"^(\|\s*{re.escape(unit)}\s*\|\s*[^|]+\|\s*[^|]+\|\s*)([^|]+)(\|\s*)([^|]+)(\|\s*)([^|]+)(\|)$"
    )
    for ln in lines:
        m = pattern.match(ln)
        if m:
            out_lines.append(f"{m.group(1)}[DONE] {m.group(3)}{badge} {m.group(5)}`{short_sha}` {m.group(7)}")
            updated = True
        else:
            out_lines.append(ln)
    if not updated:
        raise ValueError(f"Unit {unit} not found in PROGRESS.md")
    prog_path.write_text("\n".join(out_lines) + "\n", encoding="utf-8")
    print(f"PROGRESS_UPDATED | UNIT={unit} | STATUS=[DONE] | PASS={badge} | SHA={short_sha}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    sub.add_parser("preflight", help="verify host tools, repo HEADs, and contract reference")

    p_next = sub.add_parser("next", help="show next ready slices and checkpoint status")
    p_next.add_argument("--profile", choices=("m1-core", "ga"), default="ga")
    p_next.add_argument("--mode", choices=("PASS-1", "PASS-2"), default="PASS-1")

    p_exec = sub.add_parser("exec-prompt", help="emit deterministic Stage 1 prompt for Codex")
    p_exec.add_argument("unit", help="unit ID e.g. P0.1, P0.3a, P2.4b")
    p_exec.add_argument("--mode", choices=("PASS-1", "PASS-2"), default="PASS-1")
    p_exec.add_argument("--base", default=None, help="override BASE_SHA")

    p_cp = sub.add_parser("checkpoint-prompt", help="emit checkpoint or final review prompt")
    p_cp.add_argument("stage", choices=("cp1", "cp2", "final"))

    p_scout = sub.add_parser("scout-prompt", help="optional recovery-only scout prompt")
    p_scout.add_argument("unit", help="unit ID e.g. P0.1, P0.3a")

    p_mark = sub.add_parser("mark-done", help="update PROGRESS.md row after merge")
    p_mark.add_argument("unit", help="unit ID e.g. P0.1, P0.3a")
    p_mark.add_argument("sha", help="merged candidate commit SHA")
    p_mark.add_argument("--mode", choices=("PASS-1", "PASS-2"), default="PASS-1")

    args = parser.parse_args()
    if args.cmd == "preflight":
        return cmd_preflight()
    if args.cmd == "next":
        return cmd_next(args.profile, args.mode)
    if args.cmd == "exec-prompt":
        return cmd_exec_prompt(args.unit, args.mode, args.base)
    if args.cmd == "checkpoint-prompt":
        return cmd_checkpoint_prompt(args.stage)
    if args.cmd == "scout-prompt":
        return cmd_scout_prompt(args.unit)
    if args.cmd == "mark-done":
        return cmd_mark_done(args.unit, args.sha, args.mode)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        sys.exit(1)
