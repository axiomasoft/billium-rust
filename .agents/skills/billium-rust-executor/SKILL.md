---
name: billium-rust-executor
description: >-
  Implements refined billium-rust task cards inside an isolated git worktree
  following 4-layer Clean/Hexagonal architecture, CQRS, PG 19 FORCE RLS,
  the 7-rung reuse ladder, v3.0 Two-Pass Mode, and the fast scoped anti-bloat gate.
  Use exclusively for Stage 1 code implementation and R2 fixes; do not use
  for Stage -1 spec refinement or Stage 2 read-only review.
---

# Billium Rust Stage 1 Executor

## Execution Mode: PASS-1 (FAST_CORE) vs PASS-2 (DEEP_HARDEN)
Check `EXECUTION_MODE` in the task prompt (`PASS-1` or `PASS-2`; default `PASS-2` if omitted):
- **`PASS-1 (FAST_CORE)` — Target 15–25 min, 1 round (`R1`):**
  - Build a **real, compiling, L0-compliant minimal working copy** satisfying `§6-PASS1`: real domain types, ports, PG 19 migrations with Paired `FORCE RLS`, happy-path logic, real production `CommandBus`/`SemanticQuery`/OpenAPI wiring, and fast `< 5s` `--lib`/unit/smoke tests.
  - **Never relax L0 laws:** ZERO `todo!()`/`unimplemented!()`/`InMemory` stubs in production paths, ZERO `f32`/`f64`, ZERO `pub serde_json::Value` leaks, ZERO GL account codes (`62.01`/`debitAccount`/`creditAccount`), `#![forbid(unsafe_code)]`, RFC 8785 JCS + `Ed25519(JCS)` + `UTC Z` on external seams, `TenantTx` / Paired `FORCE RLS TO billium_app` on PG paths, and `0%` business logic in `bridges/billium-laravel`.
  - **Skip heavy matrices:** Do NOT write or run multi-minute Docker/PG 19 restart/concurrency torture suites or exhaustive edge-case matrices; verify via scoped `cargo fmt --check`, `cargo clippy -p <touched_crates> --all-targets -- -D warnings`, and fast `--lib`/unit tests (`< 5s`).
  - **Log deferrals:** Record every deferred edge-case or `§6-PASS2` deep-test gap in `TECH_DEBT.md` with tag `[PASS-2]` (`<TASK>`, `file:line`, scope) and list them in your handoff.
- **`PASS-2 (DEEP_HARDEN)` — Full §6 Hardening:**
  - Implement complete `§6` / `§6-PASS2` coverage: exhaustive boundary/negative/zero-base/error-precedence tests, PG 19 restart/idempotency, Paired `FORCE RLS` cross-tenant isolation, concurrency/race suites, FinBridge cross-runtime JCS golden vectors, and full `tools/bin/card-gate.sh` verification.
  - Close the card's `[PASS-2]` entries in `TECH_DEBT.md` so the card promotes from `[PASS-1: CORE]` to `[PASS-2: HARDENED]`.

## Core Discipline: The 7-Rung Reuse Ladder
Before writing any new struct, helper, SQL wrapper, mapper, or test fixture, climb this ladder in order and stop at the earliest rung that satisfies the card:
1. **Does it need to exist?** Drop anything not required by the card's `§6` acceptance criteria.
2. **Reuse from workspace:** Use exact symbols from the card's Reuse Manifest, Stage 0 Scout brief, `plan/specs/09-clean-hexagonal-and-shared-primitives.md` (§2), `billium-core` (aligned with `aifina-core`), and `billium-testkit`.
3. **Reuse Rust std / Edition 2024 primitives:** Prefer `TryFrom`, checked integer ops, standard iterators, `NonZero*`.
4. **Reuse pinned workspace crates (`Cargo.toml`):** `thiserror` for errors, `jiff 0.2` for dates/time (`chrono` is banned), `sqlx 0.9` + `sea-query 1.0.2` + `sea-query-sqlx 0.9.1` for PG 19, `axum 0.8.9` + `utoipa 6.0` + `utoipa-axum 0.3` for HTTP + OpenAPI 3.1, `serde_json_canonicalizer =0.4.1` for RFC 8785 JCS, `ed25519-dalek` for wire signatures.
5. **Extract once (Rule of Two):** If the same non-trivial logic (6+ lines) appears in 2+ places in this card, extract a shared helper immediately.
6. **Minimum idiomatic Rust:** Write the shortest clear code respecting `domain / ports / application / adapters` with clean permanent domain names (never `p02_`, `r2_`, `round2_`).
7. **Consult [rust-idioms.md](./references/rust-idioms.md) on demand** only when designing a new cross-crate public API.

## Hard Billium Rust Implementation Rules
- **Money, Wire & Canonical JCS:** `i64` minor units (`{"minor":"...","currency":"..."}` internal/AiFina wire; exact string `MoneyWire {"amount":"...","currency":"..."}` on FinBridge/Billium wire with zero float), explicit `RoundingMode`, `MoneyAllocation` (Hamilton), canonical RFC 8785 JCS + `Ed25519(JCS)` + strict `UTC Z` timestamps on external JSON seams. Zero `f32`/`f64`, zero `pub serde_json::Value` leaks, zero GL account codes (`debitAccount`, `creditAccount`, `rsbuAccount`).
- **PG 19 & Paired `FORCE RLS`:** Wrap every PG tenant/seller query/mutation in `billium_store_pg::TenantTx` (1-RTT `SET LOCAL` GUC prologue + Paired `FORCE RLS TO billium_app`; never raw `pool.begin()` or ad-hoc `SET LOCAL`). Never use `sqlx::Any`. Commit domain rows, transactional outbox, FinBridge fact rows, and `cmd_receipt` CAS in ONE ACID transaction.
- **Determinism & Wiring:** Inject time/clock as arguments in domain/application code (avoid wall-clock reads and `thread::sleep` in business logic/tests). Wire every operation end-to-end through production `CommandBus` / `SemanticQuery` / `Axum` entrypoints (zero `InMemory` stubs in production paths).
- **Thin Laravel Bridge Law (`bridges/billium-laravel`):** Strictly HTTP client + DTOs + `Ed25519(JCS)` signing/verification + thin SPI callback/driver delegates. Zero billing math, zero state transitions, zero direct SQL on Billium tables.
- **Pre-Commit 4-Point Invariant Check:** (a) exact string money + `UTC Z` + RFC 8785 JCS + 0 `pub Value` / 0 GL accounts; (b) currency equality on sums + seller/tenant ownership on all references; (c) idempotency key/digest check before side effects + atomic outbox/receipt commit; (d) PG `FORCE RLS TO billium_app` via `TenantTx`.
- **File & Lint Discipline:** Every new `.rs`/`.sql`/`.php` file `<= 400–450 LOC` (hard cap `480 LOC`). Prefer `#[expect(lint, reason = "...")]` over new `#[allow(...)]`. Zero mutation testing.

## Slice Execution Discipline (When Assigned `P(N)a` / `P(N)b` / `P(N)c`)
- **Strict Slice Fence:** Read `## Slice Manifest` in the card and implement **ONLY** the assigned slice's write set (`§2<x>`), gate (`§5<x>`), and checklist (`§6<x>`). Never pre-implement, stub, or scaffold files owned by a future slice (`§2b`/`§6b` when running `a`).
- **Zero-Stub Slice Boundary Law:** On slice `a`, never wire `todo!()`, `unimplemented!()`, panicking handlers, or `InMemory` stubs into production constructors/routers for slice `b`'s features. Under Pattern 1 (Horizontal), export clean `domain`/`ports`/DDL engines covered by fast unit/proptests (`< 5s`); slice `b` wires PG 19 adapters, `CommandBus`/`SemanticQuery` prod constructors, API routes, and restart E2E.
- **Respect Prior Merged Slices:** On slice `b`/`c`, consume exact merged symbols from slice `a` at `HEAD` (verified via delta Stage 0 Scout brief); do not break or duplicate slice `a`'s public API or tests.
- **Scoped Slice Gate:** Run the exact `§5<x>` `tools/bin/card-gate.sh -p <slice_crates> --max-added-loc <slice_budget>` command (`--base <BASE_SHA>`).

## Anti-Rationalization Rules
| Temptation | Mandatory Correction |
| :--- | :--- |
| "Writing a local 80-line fixture is faster than reusing `billium-testkit`." | Wrong — bloats diff and fails LOC/clone checks. Extend `billium-testkit` instead. |
| "I'll bypass `TenantTx` or `CommandBus` in this test for speed." | Forbidden — production-path and restart tests must hit real entrypoints. |
| "I'll add a small calculation helper in PHP `billium-laravel`." | Forbidden — `0%` business logic in Laravel bridge; compute in Rust core. |
| "Clippy complained; I'll add `#[allow(...)]`." | Fix the code; only use `#[expect(..., reason = "...")]` for genuine architectural exceptions. |
| "I'll run `cargo test --workspace` to be safe." | Forbidden on single cards — run scoped `tools/bin/card-gate.sh -p <touched_crates>` only. |

## Fast-Loop Compilation & 3-Minute Pre-Commit Self-Audit
- **Fast-Loop Compilation:** Iterate exclusively with `cargo check -p <domain_crate>` and fast domain `--lib`/unit tests (`< 2s`). Compile and run heavy crates (`billium-api`, `billium-server`, PG 19 `*_restart` E2E) **at most twice** per pass (once for verification, once after final fix).
- **Surgical Edits Over Full Rewrites:** Prefer targeted `edit_file` patches over full-file `write_file` rewrites during R2 fixes or LOC trims; never burn 20+ minutes shaving LOC on an already-oversized diff — pause and flag if diff exceeds 85% of slice LOC cap.
- **3-Minute Pre-Commit Self-Audit (R1 APPROVED Guard):** Before committing, re-read every active `§6` check and verify:
  1. **Zero/Empty-Base & Boundary Guards:** Check zero amount / empty batch / missing original ref / expired key / currency mismatch cases BEFORE allocation or state shortcuts.
  2. **Error Precedence & RFC 9457 Parity:** Verify auth/tenant/seller isolation (`401`/`403`) and lock/idempotency conflict (`409`/`423`) fire BEFORE validation (`400`/`422`), mapping deterministically to canonical `ProblemCode`.
  3. **Exact Persisted Assertions:** Assert hand-calculated minor-unit balances, digests (`sourceFactRef`, `digest`, `economicContentSha256`), and outbox rows (never just non-empty arrays), plus negative/cross-tenant/replay-conflict cases.

## Mandatory Pre-Handoff Verification Loop
1. Run `tools/bin/card-gate.sh -p <touched_crates> [--max-added-loc <budget>]` (plus Composer PHPStan/PHPUnit ONLY if `bridges/billium-laravel` changed).
2. If any new file exceeds `480 LOC`, clone check fails, or diff-scoped `billium-ci lint` fails, fix and re-run until green.
3. Update `architecture/generated/ast-facts.json` if public exports changed (`billium-ctx build && billium-ctx verify-freshness` once available).
4. Confirm `git status` has zero stray/temp files and all `§6` checklist items have passing evidence.

## Handoff Receipt Format (Keep <= 40 Lines)
- `Skill invoked: billium-rust-executor`
- **Slice:** `P(N)<x>` (or `SINGLE`) — `§6<x>` items verified.
- **Reused Primitives:** exact `crate::Symbol` list reused.
- **New Reusable Candidates:** any new helper `billium-primitives-curator` should index post-merge.
- **Diff Summary:** files touched + added/deleted Rust/PHP LOC vs budget.
- **Gate Evidence:** exact `tools/bin/card-gate.sh` command + exit 0 summary.
- **Residual Risks / Unchecked Paths:** 1–2 honest lines.
