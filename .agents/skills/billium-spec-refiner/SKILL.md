---
name: billium-spec-refiner
description: >-
  Refines raw billium-rust task cards during Stage -1 before coding begins.
  Produces a verified Reuse Manifest from architecture/generated/ast-facts.json
  and plan/specs/09-clean-hexagonal-and-shared-primitives.md, a 4-layer
  Clean/Hexagonal and PG 19 FORCE RLS delta plan, a hard Rust LOC budget, and
  numbered section-6 acceptance checks. Use exclusively for Stage -1 spec
  refinement; do not use for Stage 1 code implementation or Stage 2 read-only review.
---

# Billium Rust Stage -1 Deep Card Detailing Refiner

## Objective
Eliminate ambiguity and code bloat **before** `Stage 1 Executor` writes a line of Rust or PHP. Every refined card must be implementable within 20–35 minutes and reach `R1 APPROVED`.

## PASS-1 Fast-Refinement Option (v3.0 Two-Pass Mode)
- When `EXECUTION_MODE=PASS-1`, run a compact 5–10 min refinement targeting a 15–25 min `R1` `FAST_CORE` implementation.
- Emit a compact **Reuse Manifest** (key workspace `crate::Symbol` / `billium-core` / `billium-testkit` hooks + "Do NOT Re-Implement") and minimal file plan (`<= 450 LOC`/file, hard cap `480 LOC`).
- Emit minimal **`§6-PASS1` (Core Checks)**: real domain types, ports, PG 19 DDL + Paired `FORCE RLS`, happy-path logic, production `CommandBus`/`SemanticQuery`/OpenAPI wiring, L0 laws, and fast `< 5s` `--lib`/unit smoke tests (`0` stubs, `0` Docker).
- Park deep edge-cases, PG 19 restart/concurrency/RLS isolation matrices, and chaos/replay suites in **`§6-PASS2` (Deferred Hardening)** for `PASS-2` (`TECH_DEBT.md` `[PASS-2]`).

## Mandatory Procedure (Execute in Order)
0. **Classify `SINGLE` vs `SLICE (a, b[, c])` (Smart Slicing v2.4):** Check if the card exceeds `<= 3,500` total LOC (`<= 2,200` Rust LOC), bundles `>= 3` subsystems, mixes heavy pure domain/AR math with PG 19 adapters/API/E2E, or spans Rust core + Thin Laravel Bridge (`bridges/billium-laravel`).
   - If `SINGLE`: proceed with unified `§2`, `§5`, `§6` (`--max-added-loc <= 2200`).
   - If `SLICE`: keep ONE card `.md` file on disk, pick the exact pattern (`Pattern 1: Horizontal`, `Pattern 2: Vertical`, or `Pattern 3: Rust Core + Thin Laravel Bridge`), and emit a machine-readable `## Slice Manifest` table (`Slice | Pattern | Executor | Reviewer | Max Added Rust LOC | Scope | Gate Cmd`) with `1,000–2,200` Rust LOC per slice.
   - Partition `§2`, `§5`, and `§6` into `§2a/§2b[/§2c]`, `§5a/§5b[/§5c]`, and numbered `§6a` (`6a.1..6a.N`) / `§6b` (`6b.1..6b.M`) [/ `§6c`] such that `union(§6a, §6b[, §6c]) == §6`, every slice compiles/merges green with **zero production stubs**, and slice `a` explicitly lists deferred `b`/`c` items as `DEFERRED_TO_SLICE(b|c)`.
1. **Verify Ground Truth at `HEAD`:** Read `plan/00-ARCHITECTURE-BOUNDARY.md`, the raw card, `architecture/generated/ast-facts.json` (via `billium-ctx locate|slice` once available, else `rg`/`git ls-files`), and `plan/specs/09-clean-hexagonal-and-shared-primitives.md` (§2). For version-sensitive crates (`sqlx 0.9`, `sea-query 1.0.2`, `axum 0.8.9`, `utoipa 6.0`, `jiff 0.2`, `serde_json_canonicalizer =0.4.1`, `ed25519-dalek 2.1`), verify exact live signatures via `docs-rs-mcp` or `Cargo.lock` so Stage 1 never guesses.
2. **Compile the Mandatory Reuse Manifest:** List exact existing workspace symbols Stage 1 MUST reuse (`crate::path::Symbol` — why), shared fixtures in `billium-testkit`, and an explicit "Do NOT Re-Implement" list (never duplicate `Money`, `WireMoney`, `MoneyAllocation`, `PrefixedUlid`, `Rfc8785Jcs`, `TenantTx`, `OutboxPort`, or `TestPg19`).
3. **Define the 4-Layer & PG 19 RLS Delta (if persistence is touched):** Map exact owners across `domain / ports / application / adapters`:
   - `domain/`: `#![forbid(unsafe_code)]`, `0` I/O/SQL/HTTP, `i64` minor units, explicit `RoundingMode`, `jiff 0.2` injected clocks.
   - `ports/`: traits only, `0` `axum`/`sqlx`/`tokio`.
   - PG 19 (`billium-store-pg`): `TenantTx` (1-RTT `SET LOCAL` GUC prologue), Paired `ENABLE + FORCE RLS` `TO billium_app`, `sea-query 1.0.2` / `sql/**/*.sql`, transactional Outbox + `cmd_receipt` CAS.
   - Thin Laravel Bridge (`bridges/billium-laravel`): OpenAPI 3.1 HTTP DTOs + `Ed25519(JCS)` signer/verifier + thin SPI delegate ONLY (`0%` business logic).
4. **Lock File Plan & Hard LOC Budget:** List exact files to modify/create (every new `.rs`/`.sql`/`.php` file `<= 400–450 LOC`, absolute cap `480 LOC`, zero phase/round prefixes like `p02_`/`r2_`) and set `--max-added-loc` (typical card `600–1400` added Rust LOC; split if genuinely `> 2200`).
5. **Lock Numbered `§6 Shared Verification Checklist` & Gate Command:** Map each invariant (integer `Money` + `RoundingMode`, RFC 8785 JCS + `Ed25519(JCS)`, `UTC Z`, `FORCE RLS TO billium_app`, zero GL account codes, prod-path restart/idempotency test, zero `InMemory` stubs) to a numbered item and exact `tools/bin/card-gate.sh -p <crates> --max-added-loc <N>` command.

## Anti-Rationalization Rules
| Excuse | Required Action |
| :--- | :--- |
| "Stage 1 will find existing helpers on its own." | False — agents duplicate helpers under context pressure. Put exact `crate::path` entries in the Reuse Manifest. |
| "The card naturally needs 5k+ LOC." | Emit a `## Slice Manifest` (Pattern 1/2/3) with per-slice `§2a/§2b`, `§5a/§5b`, `§6a/§6b` budgets (`1,000–2,200` Rust LOC each) inside the same card file. |
| "Edge cases can be decided during coding." | Stage 1 runs autonomously. Resolve rounding, idempotency conflict, RLS, and error-code ambiguities now. |

## Required Output Structure
Start with `Skill invoked: billium-spec-refiner`, followed by:
0. `Slice Classification & ## Slice Manifest` (if `SLICE`)
1. `Scope & Affected Crates` (with verified `BASE_SHA`)
2. `Reuse Manifest (Mandatory)`
3. `4-Layer & PG 19 RLS / Thin Bridge Delta`
4. `File Plan & LOC Budget` (`--max-added-loc`, partitioned into `a/b[/c]` when `SLICE`)
5. `§6 Shared Verification Checklist & Exact Gate Command` (partitioned into `a/b[/c]` when `SLICE`, and `§6-PASS1` / `§6-PASS2` when `EXECUTION_MODE=PASS-1`)
