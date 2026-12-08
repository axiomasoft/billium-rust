# 02 — Выписка wire-типов и Cargo-пинов `aifina-core` (для 100% паритета с `billium-core`)

> **Источник:** живой код `/home/vostrikov/projects/aifina/crates/aifina-rs/Cargo.toml` и `/home/vostrikov/projects/aifina/crates/aifina-rs/crates/aifina-core/src/*`.
> **Цель:** `billium-core` обязан обеспечить **100% побайтовый и семантический паритет** с `aifina-core` (либо шарить общий crate/примитивы без расхождения wire-форматов).

---

## 1. Cargo Workspace & Pinned Dependencies (Rust Edition 2024)

- **Toolchain:** `edition = "2024"`, `rust-version = "1.99.1"`, `resolver = "3"`.
- **Workspace lints (обязательны в `billium-rust`):**
  - `[workspace.lints.rust]`: `unsafe_code = "forbid"`, `missing_docs = "warn"`, `unreachable_pub = "warn"`.
  - `[workspace.lints.clippy]`: `correctness = "deny"`, `suspicious = "deny"`, `unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`, `unimplemented = "deny"`, `dbg_macro = "deny"`, `float_arithmetic = "deny"`, `lossy_float_literal = "deny"`, `undocumented_unsafe_blocks = "deny"`.
- **Ключевые пины зависимостей:**
  - Runtime & HTTP/OpenAPI: `tokio = "1.43"`, `axum = "0.8.9"`, `tower = "0.5"`, `tower-http = "0.6"`, `utoipa = { version = "6.0", features = ["axum_extras", "jiff_0_2"] }`, `utoipa-axum = "0.3.0"`, `reqwest = { version = "0.12.28", default-features = false, features = ["rustls-tls-manual-roots"] }`.
  - Time: `jiff = "0.2"` (**`chrono` запрещён**).
  - PG 19 Storage: `sqlx = { version = "0.9.1", default-features = false, features = ["runtime-tokio", "postgres", "tls-rustls"] }`, `sea-query = { version = "1.0.2", default-features = false, features = ["backend-postgres", "derive", "thread-safe"] }`, `sea-query-sqlx = { version = "0.9.1", default-features = false, features = ["sqlx-postgres"] }` (**`sqlx::Any*` и `sea-orm` запрещены**).
  - Canonical Wire & Crypto: `serde_json_canonicalizer = "=0.4.1"` (**`serde_jcs` запрещён**), `jsonschema = { version = "0.29", default-features = false }`, `ed25519-dalek = { version = "2.1", default-features = false, features = ["std"] }`, `sha2 = "0.10"`, `blake3 = "1.5"`, `hmac = "0.12"`, `hex = "0.4"`, `base64 = "0.22"`, `subtle = "2.6"`, `zeroize = "1.8"`.
  - Errors / Testing / Telemetry: `thiserror = "2.0"`, `tracing = "0.1"`, `tracing-subscriber = "0.3"`, `proptest = "1.6"`.
- **Запрещённые крейты (`banned_crates`):** `serde_jcs`, `chrono`, `sea-orm`, `serde_yaml`, `serde_yml`.
- **Профили dev/test:** `debug = 0`, `incremental = true`, `opt-level = 2..3` для `sha2`, `blake3`, `ed25519-dalek`, `curve25519-dalek`, `serde_json_canonicalizer`.

---

## 2. Канонические типы `aifina-core` (`#![forbid(unsafe_code)]`, 0 I/O)

### 2.1 Деньги, ставки, количества и даты (`money/*`)
- **`MAX_GL_MINOR: i64 = 999_999_999_999_999`** (`10^15 - 1`, точная граница IEEE-754 Excel / I-JSON).
- **`CurrencyCode([u8; 3])`**: строго 3 заглавных ASCII-символа ISO 4217 (`RUB`, `USD`, `EUR`, `KZT`, `AED`, `CNY`, `CurrencyCode::parse`).
- **`Money { minor: i64, currency: CurrencyCode }`**: проверяет `|minor| <= MAX_GL_MINOR`, checked arithmetic, обязательная проверка равенства валют (`MoneyError::CurrencyMismatch`).
- **`WireMoney { currency: CurrencyCode, minor: i64 }`** (`#[serde(deny_unknown_fields)]`):
  - Сериализуется строго как `{"currency":"RUB","minor":"1250050"}` через `decimal_i64` (отклоняет JSON-числа, ведущие нули, `-0` и выход за `i64`).
  - В `billium-rust` дополняется конвертером **`MoneyWire`** (`{"amount":"146400.00","currency":"RUB"}` по экспоненте ISO 4217) для швов `billium.accounting.fact.v1` и `payment.observation.v1` — строго в целых числах (`0` float, отклонение `+0`, `-0.00` и дробного остатка меньше минорной единицы).
- **`RationalRate { num: i64, den: i64 }`** (`den > 0`), **`RoundingMode`** (без `Default`!), **`div_rounded(num: i128, den: i128, mode: RoundingMode)`**, **`apply_rational_rate`**.
- **`QtyScaled11`** (`i128`, масштаб `10^11`, десятичная строка на wire), **`QtyMicro`** (`i64`, масштаб `10^6`, десятичная строка на wire).
- **`BusinessDate`** (`YYYY-MM-DD`, поверх `jiff::civil::Date`), **`DateRange`**.

### 2.2 Распределение Хамильтона (`domain::money_allocation`)
- **`MoneyAllocation`**: `allocate_indexed`, `allocate_keyed`, `allocate_by_rates`, `plan_cumulative_aggregate`.
- Детерминированный tie-break: остаток ↓, вес ↓, байты ключа ↑. Всегда сохраняет точную сумму и знак (`0` потерянных копеек).

### 2.3 Идентификаторы (`ulid.rs`)
- **`PrefixedUlid`**: формат `^[a-z]{3,4}_[0-7][0-9A-HJKMNP-TV-Z]{25}$` (3–4 строчные ASCII буквы + `_` + 26 символов Crockford Base32, монотонный `TEXT COLLATE "C"`).
- `PrefixedUlid::parse_with_prefix` проверяет префикс на внешней границе.
- Рекомендуемые префиксы в `billium-rust`: `ten_`, `sel_`, `pty_`, `cnt_`, `inv_`, `obl_`, `adj_`, `crn_`, `pay_`, `obs_`, `alc_`, `dis_`, `usg_`, `rat_`, `sch_`, `occ_`, `doc_`, `exe_`, `fsc_`, `col_`, `fct_`, `cmd_`, `out_`.

### 2.4 RFC 8785 JCS и лексический сканер (`jcs.rs`)
- **`IJSON_MAX_SAFE_INT = 9_007_199_254_740_991`**, **`IJSON_MIN_SAFE_INT = -9_007_199_254_740_991`**.
- **`scan_json_strict(bytes: &[u8]) -> Result<(), LexicalJsonError>`**: выполняется ДО `serde_json` десериализации; отклоняет невалидный UTF-8, любые float-литералы (`100.50`, `100.0`, `1e5`), одиночные суррогаты UTF-16 (`\uD800..\uDFFF`), некавыченные целые вне `±(2^53 - 1)` и дубликаты ключей JSON-объекта.
- **`canonicalize_jcs_bytes` / `canonicalize_jcs_string` / `canonicalize_jcs_value` / `jcs_sha256_hex`**: поверх `serde_json_canonicalizer =0.4.1`, верифицируется на 440 RFC 8785 тест-векторах + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`.

### 2.5 Ошибки RFC 9457 и контекст (`problem.rs`, `context.rs`)
- **`ProblemDetails`** (`application/problem+json; charset=utf-8`): `type`, `title`, `status`, `detail`, `instance`, `code`, `category`, `retryable`, `ownerActionRequired`, `hint`, `sameKey`, `correlationId`, `decisionRef`, `violations`.
- **`TenantCtx`**, **`ActorKind`**, **`UnitOfWork`**: передаются явно через все порты и `CommandBus`/`SemanticQuery`.
