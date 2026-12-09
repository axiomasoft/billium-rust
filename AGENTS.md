# Billium Rust (`axiomasoft/billium-rust`) — L0 Agent Laws

> **Precedence & Live-Code Law:** (1) Always read `plan/00-ARCHITECTURE-BOUNDARY.md` first — it defines the hard architectural boundary between `billium-rust` (Rust Billing Core + Thin Laravel Bridge) and `aifina` (GL / Accounting / Tax / 1C / Treasury). (2) **Live Code Wins Over Stale Docs:** if this file, a card spec, or a catalog conflicts with live Rust code at `HEAD`, trust live code and report the discrepancy explicitly in your handoff.

1. **Money, Rates & Numbers (0 `f32`/`f64`/`float`):**
   - Money: `i64` minor units (ISO 4217); on all internal/canonical JSON & JCS boundaries strictly `{ "minor": "1250050", "currency": "RUB" }` (signed decimal string, never JSON float/number). When producing/consuming FinBridge or legacy Billium `MoneyWire` envelopes (`{"amount": "146400.00", "currency": "RUB"}`), convert deterministically in exact integer arithmetic (`0` floats, no `+0`, no `-0.00`, reject fractional sub-minor remainder).
   - Ratios / Proration / Shares: exact rational arithmetic (`(num, den)` / `i128` intermediate) + **explicit `RoundingMode`** in every rule (`0` hidden defaults) + Hamilton largest-remainder allocation (`MoneyAllocation`) so sum & sign are always conserved to the exact minor unit.
   - Quantities & Usage: scaled integer representation (`i128`/`i64` decimal string on wire; `0` floats); 64-bit IDs & `cursorSeq` strictly decimal strings on JSON wire (`±(2^53 - 1)` I-JSON safety).
2. **Identifiers, Time & Canonical Wire:**
   - Internal & external PKs: **Prefixed ULID** (`sel_01J...`, `inv_01J...`, `obl_01J...`, `pay_01J...`, `alc_01J...`, `usg_01J...`, `rat_01J...`, `sch_01J...`, `doc_01J...`, `exe_01J...`, `col_01J...`, `fct_01J...`, `cmd_01J...`, monotonic `TEXT COLLATE "C"`).
   - Timestamps: strictly **UTC ISO-8601 ending in `'Z'`** (`^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,6})?Z$`) using **`jiff 0.2`** (`chrono` is banned). Reject non-UTC offsets (`+03:00`, `+00:00`) on wire for deterministic cross-runtime JCS digests. Inject clocks/time as explicit arguments in domain/application code.
   - External JSON seams (REST, Outbox, FinBridge, hashes): strictly **RFC 8785 JCS** (`serde_json_canonicalizer =0.4.1`, verified on 440 RFC 8785 vectors + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`; `serde_jcs 0.1` is banned).
   - Inter-system authentication & integrity: **`Ed25519(JCS)`** (`ed25519-dalek`, header `X-Axioma-Wire-Signature: ed25519;kid=<key_id>;sig=<base64url>`).
3. **Thick Unified Rust Billing Core + Thin Laravel Bridge & Strict AiFina Boundary:**
   - **100% billing business logic, AR subledger, usage -> rating -> schedule, execution/54-FZ fiscal SPI, dunning/collection, OpenAPI 3.1 HTTP server, and FinBridge producer in Rust** (`crates/billium-*`, Rust Edition 2024, `rustc >= 1.99.1`, `#![forbid(unsafe_code)]` in domain crates).
   - **0% business logic in Thin Laravel Bridge (`bridges/billium-laravel`):** Strictly typed HTTP/OpenAPI 3.1 client, `Ed25519(JCS)` request/webhook signer/verifier, thin SPI callback/driver bridge adapters, and Laravel DI/routing bindings. **0% money arithmetic, 0% state machines, 0% direct SQL against Billium PG tables** in PHP.
   - **Zero GL / Zero Shared DB with AiFina:** `billium-rust` owns AR subledger & operational billing ONLY. Never emit GL account codes (`62.01`, `90.01`, `debitAccount`, `creditAccount`, `rsbuAccount`) or hardcode country tax accounting rules inside `billium-rust`. Communicate with `aifina` strictly over immutable signed envelopes (`billium.accounting.fact.v1`, `billium.reconciliation.subledger_balance.v1`, `payment.observation.v1`) via `Ed25519(JCS)`.
   - All writes go through `CommandBus`; all reads/projections through `SemanticQuery`. `crates/billium-ports` has `0` `axum`/`sqlx`/`tokio` imports.
4. **Persistence & Security (PostgreSQL 19 `FORCE RLS`):**
   - Single PostgreSQL 19 data plane via `billium-store-pg` (`sqlx 0.9` + `sea-query 1.0.2` + `sea-query-sqlx 0.9.1`; `sqlx::Any*` is banned).
   - Every tenant/seller query or mutation runs inside **`TenantTx`** (1-RTT `SET LOCAL` GUC prologue) over tables protected by **Paired `ENABLE + FORCE ROW LEVEL SECURITY`** (`axg_tenant AS RESTRICTIVE` + `axg_scope_* AS PERMISSIVE` `TO billium_app`).
   - Outbox events, idempotency receipts (`cmd_receipt`), and FinBridge fact projections commit in the **same ACID transaction** as domain state transitions.
5. **Reuse First & Clean Acyclic Naming:**
   - Align wire primitives, JCS, `Money`, `WireMoney`, `MoneyAllocation`, `PrefixedUlid`, `ProblemDetails` (RFC 9457), `TenantCtx`, and `UnitOfWork` 100% with `aifina-core` contracts (shared crate or byte-identical parity).
   - Never hand-roll crypto, JCS, or >250 LOC low-level infra without ADR. Banned crates: `serde_jcs`, `chrono`, `sea-orm`, `serde_yaml`, `serde_yml`.
   - **Clean Domain Naming (No Phase/Round Prefixes):** Never name files, modules, structs, or tests after plan phases or review rounds (`p02_`, `r2_`, `round2_`). Always use clean, permanent domain names (e.g. `ar_allocation_reversal_test`, `finbridge_fact_digest_test`).
6. **4-Layer Clean/Hexagonal, File Caps & Verification:**
   - **4-Layer Clean/Hexagonal:** Every Rust crate obeys `src/domain/`, `src/ports/`, `src/application/`, `src/adapters/` with inward-only dependencies and `<= 450 LOC` per new `.rs`/`.sql`/`.php` file (hard cap `480–500 LOC`).
   - **ZERO MUTATION TESTING:** Never write or run mutation tests (`cargo-mutants`, `rls-mutations`, mutant suites) anywhere in this repo unless explicitly instructed by the owner.
   - **SCOPED CARD GATE:** On each card/slice, run `tools/bin/card-gate.sh -p <touched_crates> [--max-added-loc <budget>]` (`cargo fmt --all -- --check`, `cargo clippy -p <touched_crates> --all-targets -- -D warnings`, `cargo test -p <touched_crates>`, plus PHPStan/PHPUnit ONLY if `bridges/billium-laravel` was touched). Never run full `--workspace` on single cards; full `--workspace` runs once at Phase GREEN.
   - **Fast Tests:** Keep 90% of tests in fast domain crates (`< 2s`, no Docker); for PG 19 integration tests share 1 `OnceLock<TestPg19>` container per test file.
7. **Minimal-Change Discipline & Stage Skills:**
   - **Reuse before writing:** Check `architecture/generated/ast-facts.json` (`billium-ctx locate|slice`), `plan/specs/09-clean-hexagonal-and-shared-primitives.md` (§2), and `billium-testkit` before writing helpers, fixtures, or DDL.
   - **Surgical diffs & zero bloat:** Touch only card-scoped files; prefer `#[expect(..., reason = "...")]` over new `#[allow(...)]`.
   - **Stage skills (`.agents/skills/`, invoke explicitly per stage):** `billium-spec-refiner` (Stage -1), `billium-rust-executor` (Stage 1), `billium-pragmatic-reviewer` (Stage 2), `billium-primitives-curator` (post-merge catalog sync).

## Naming Law
- `billium-rust` is ONLY the temporary repository name. ALL internal Rust crates (`billium-core`, `billium-ledger`, `billium-rating`, `billium-api`, etc.), PHP/Laravel namespaces (`Billium\...`), package names, and wire prefixes MUST use **`billium` / `Billium`** (never `billium_rust`).
