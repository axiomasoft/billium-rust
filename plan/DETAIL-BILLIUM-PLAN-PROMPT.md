# Промпт для ИИ-архитектора: полная детализация пофазного плана реализации `axiomasoft/billium-rust` (`Phase 00 .. Phase 0N`)

> **Как использовать:** скопируй текст из блока ниже и передай в свежую сессию ИИ-архитектора (`codex/gpt-6.2-astra (high)` или `agy/gemini-4-neon-high`) в корне репозитория `/home/vostrikov/projects/packages/billium-rust`.

---

```text
Ты — Главный архитектор проекта `axiomasoft/billium-rust` (`/home/vostrikov/projects/packages/billium-rust`).
Твоя задача — на основе всех собранных материалов в этом репозитории и исходного PHP/Laravel пакета `/home/vostrikov/projects/packages/billium` спроектировать и записать в репозиторий **полный, готовый к автономному исполнению пофазный план реализации (`Phase 00 .. Phase 0N`)**: чистый **Rust Billing Core + OpenAPI 3.1 HTTP Server + Thin Laravel Bridge (`bridges/billium-laravel`)**, на 100% выровненный с **AiFina 2.0** (`/home/vostrikov/projects/aifina`).

===============================================================================
1. ОБЯЗАТЕЛЬНЫЕ СТАРТОВЫЕ ЧТЕНИЯ (ПРОЧИТАЙ ВСЕ ДО ПРОЕКТИРОВАНИЯ)
===============================================================================
1. `AGENTS.md` — все L0-законы `billium-rust` (общие с `AiFina 2.0`).
2. `plan/00-ARCHITECTURE-BOUNDARY.md` — жёсткая граница `billium-rust` ↔ `aifina` (0 общей БД, 0 счетов ГК, `Ed25519(JCS)`, `0%` логики в Laravel).
3. `plan/EXECUTION-ROSTER-AND-ORCHESTRATOR-PROMPT.md` — протокол исполнения (`v2.2`–`v2.4` Smart Slicing, `v3.0` Two-Pass Mode `PASS-1 / PASS-2`, ростер Пар A/B без `Hydrogen` в Stage 1, Scoped Card Gate, 0 mutation tests).
4. `.agents/skills/billium-{spec-refiner,rust-executor,pragmatic-reviewer,primitives-curator}/SKILL.md` — точный формат карточек, `## Slice Manifest`, Reuse Manifest и `§6-PASS1` / `§6-PASS2`.
5. Все файлы в `plan/materials/`:
   - `plan/materials/README.md`
   - `plan/materials/01-php-billium-inventory.md` (8 модулей, 152 таблицы PG 19, 24 host-порта, разрыв `AccountingFactMapper` vs `billium.accounting.fact.v1`)
   - `plan/materials/02-aifina-core-wire-types.md` (живые wire-типы `aifina-core` и Cargo-пины)
   - `plan/materials/03-aifina-licensing-tariffler-contracts.md` (связка с `Tariffler` / `aifina-licensing` / `ControLLM` `per_unit@2` / `INV-BILL-2`)
   - `plan/materials/aifina/P9.1-finbridge-billium-10facts-9801-quarantine-and-acc62-recon.md`
   - `plan/materials/aifina/P0.6-billium-contracts-dart-jcs-22pct-and-5b-prs.md`
   - `plan/materials/aifina/02-ecosystem-seams-finbridge-section.md`
   - `plan/materials/aifina/09-clean-hexagonal-and-shared-primitives.md`
   - `plan/materials/schemas/*.json` (`finbridge-accounting-fact.v1.schema.json`, `billium-accounting-fact.v1.schema.json`, `billium-reconciliation-account-balance.v1.schema.json`, `billium-payment-observation.v1.schema.json`, `rfc8785-jcs-and-source-fact-ref-vectors.json`)
6. При необходимости точечной сверки доменных инвариантов — читай (read-only) `/home/vostrikov/projects/packages/billium/specs/{modules.json,versions/0.3.0/*}` и `packages/core/modules/*` (НЕ редактируй файлы за пределами `/home/vostrikov/projects/packages/billium-rust`!).

===============================================================================
2. НЕРУШИМЫЕ L0-ЗАКОНЫ И ТЕХНИЧЕСКИЙ СТЕК (ОБЯЗАТЕЛЬНЫ В КАЖДОЙ КАРТОЧКЕ)
===============================================================================
- **Язык и стек ядра:** Rust Edition 2024 (`rustc >= 1.99.1`, `resolver = "3"`), `#![forbid(unsafe_code)]` в доменных крейтах, `sqlx 0.9.1`, `sea-query 1.0.2`, `sea-query-sqlx 0.9.1` (`sqlx::Any*` и `sea-orm` запрещены), `axum 0.8.9`, `utoipa 6.0` + `utoipa-axum 0.3`, `jiff 0.2` (`chrono` запрещён), `serde_json_canonicalizer =0.4.1` (`serde_jcs 0.1` запрещён), `ed25519-dalek 2.1`, `jsonschema 0.29`, `thiserror 2.0`, `proptest 1.6`.
- **Деньги и математика:** строго `i64` minor units (0 `f32`/`f64`, clippy `float_arithmetic = "deny"`). На внутренних/AiFina JSON-границах — `{ "currency": "RUB", "minor": "1250050" }` (`WireMoney`); на FinBridge/Billium `MoneyWire` — точное строковое представление `{"amount": "146400.00", "currency": "RUB"}` с целочисленной конвертацией по ISO 4217 без `+0` и `-0.00`. Рациональные доли (`RationalRate`), явный `RoundingMode` (без `Default`), распределение Хамильтона (`MoneyAllocation`).
- **Идентификаторы, время и каноничность:** `PrefixedUlid` (`sel_`, `inv_`, `obl_`, `pay_`, `alc_`, `usg_`, `rat_`, `sch_`, `doc_`, `exe_`, `fsc_`, `col_`, `fct_`, `cmd_`, `TEXT COLLATE "C"`), `cursorSeq` и `billiumLegalDocId` — десятичные строки (`^[1-9][0-9]{0,18}$`), строгие UTC `'Z'` временные метки, RFC 8785 JCS (440 векторов + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`), подпись `X-Axioma-Wire-Signature: ed25519;kid=<kid>;sig=<base64url>`.
- **БД и изоляция:** собственная БД PostgreSQL 19 (`billium-store-pg`), каждый запрос/мутация внутри `TenantTx` (1-RTT `SET LOCAL` GUC prologue), все тенантные таблицы защищены Paired `ENABLE + FORCE ROW LEVEL SECURITY` (`axg_tenant AS RESTRICTIVE` + `axg_scope_* AS PERMISSIVE TO billium_app`). Атомарный commit доменного состояния + `cmd_receipt` CAS + Transactional Outbox + FinBridge Fact Projection в одной транзакции.
- **Граница с AiFina и продуктовая нейтральность (`ADR-008`, `ADR-066`):** `0` общей БД с `aifina`, `0` счетов ГК (`debitAccount`/`creditAccount`/`rsbuAccount` запрещены), `0` упоминаний `aifina` внутри публичных JSON-схем и доменных крейтов (совместимые маршруты `/api/v1/aifina/*` — тонкие алиасы в `billium-api`).
- **4-слойная Clean/Hexagonal архитектура:** в каждом доменном крейте `src/{domain,ports,application,adapters}/` (в `billium-ports` `0` `axum`/`sqlx`/`tokio`), каждый файл `<= 450 LOC` (абсолютный потолок `480 LOC`), **0 префиксов фаз/раундов** (`p02_`, `r2_`) в именах файлов и символов.
- **Thin Laravel Bridge (`bridges/billium-laravel`, PHP 8.6 / Laravel 13):** строго `0%` бизнес-логики, `0%` денежной арифметики, `0%` конечных автоматов, `0%` прямых SQL-запросов к таблицам `billium_*`. Только типизированный OpenAPI 3.1 HTTP-клиент, `Ed25519(JCS)` signer/verifier, RFC 9457 `ProblemException`, ServiceProvider, маршруты webhook-прокси и тонкие SPI-адаптеры host-портов (платёжные/фискальные/рендер-драйверы).
- **Тесты и гейты:** **ZERO MUTATION TESTING** (`cargo-mutants` и `rls-mutations` запрещены навсегда). 90% тестов в быстрых доменных крейтах (`< 2s`, без Docker); PG 19 интеграционные тесты делят 1 `OnceLock<TestPg19>` контейнер на файл. На каждой карточке — строго Scoped Card Gate (`tools/bin/card-gate.sh -p <touched_crates> --max-added-loc <N>`).

===============================================================================
3. РЕКОМЕНДУЕМАЯ ПОФАЗНАЯ СТРУКТУРА (`Phase 00 .. Phase 08`) И КРЕЙТ-DAG
===============================================================================
Спроектируй чистый ацикличный граф крейтов (`Cargo.toml` workspace в корне) и пофазную дорожную карту, закрывающую **100% возможностей** 8 модулей PHP Billium + нативный FinBridge + Thin Laravel Bridge (можешь уточнить границы фаз/карточек, если аргументируешь лучшее разбиение):

- **Phase 00 — Workspace Foundation, `billium-core`, `billium-ports`, Anti-Decay CI (`billium-ci`, `billium-ctx`, `tools/bin/card-gate.sh`) & Testkit:**
  - Каркас Cargo workspace (Rust Edition 2024, `clippy.toml`, lints, профили).
  - `billium-core` (100% паритет с `aifina-core`: `Money`, `WireMoney`, `MoneyWire`, `CurrencyCode`, `RationalRate`, `RoundingMode`, `MoneyAllocation`, `PrefixedUlid`, `BusinessDate`, `DateRange`, `scan_json_strict`, RFC 8785 JCS 440 векторов, `Ed25519(JCS)` signer/verifier, RFC 9457 `ProblemDetails` с 30+ кодами `billium.*`, `TenantCtx`, `UnitOfWork`).
  - `billium-ports` (`CommandBus`, `SemanticQuery`, `OutboxPort`, `IdempotencyPort`, host SPI порты — `0` `axum`/`sqlx`/`tokio`).
  - `billium-ci` (diff-scoped lint: 0 float, 0 unsafe, 0 GL accounts, 0 `serde_jcs`/`chrono`/`sqlx::Any`, 0 phase prefixes, 440 JCS gate, LOC cap), `billium-ctx` (`architecture/generated/ast-facts.json`), `tools/bin/card-gate.sh`, `billium-testkit` (`OnceLock<TestPg19>`, детерминированные часы/ID).
- **Phase 01 — PG 19 Data Plane (`billium-store-pg`), `TenantTx` + Paired `FORCE RLS`, Platform Core (`billium-platform`):**
  - `TenantTx` (1-RTT `SET LOCAL` GUC prologue), Paired `ENABLE + FORCE RLS TO billium_app`, схема и миграции (`sqlx 0.9` + `sea-query 1.0.2`).
  - Idempotency receipts (`cmd_receipt` + key/digest conflict + TTL), финансовые сессии и `money_commit_log`, Transactional Outbox + Cursor Feed (`open / bootstrap / bootstrap_ack / read`), Inbox + conflict quarantine, installation/module state & compositions (`embedded-commerz`, `standalone-billium`, `remote-billium`, `ledger-only`), authority routing.
- **Phase 02 — AR Subledger Core (`billium-ledger`):**
  - Обязательства (`obligation.prepare.v1`), счета (`invoice`, `invoice_line`), корректировки (`adjustment`), кредит-ноты (`credit_note` с `originalFactRef`), клиентский кредит (`customer_credit`), списания (`write_off`), `settlement_intent/target/closure`.
  - Приём платёжных наблюдений `payment.observation.v1` (`ObservationApplier`, парковка при разрыве последовательности `observation_park` → HTTP `202 ledger.observation_custody.v1`, `owner_binding`/`owner_proof`), детерминированные аллокации и реалокации (`allocation.applied`, `allocation.reversed`, `allocation.reallocate`), учёт расхождений (`ledger_discrepancy` → `exposure.*`), запросы (`paymentStatus`, `dueObligations`, `obligation`, `invoice`, `allocationByOperation`, `refundAuthorization`).
- **Phase 03 — Usage, Rating & Schedule Pipeline (`billium-usage`, `billium-rating`, `billium-schedule`):**
  - `billium-usage`: приём `usage.fact.v1/v2` (`BC-ENV-45` точные целые, идемпотентность `source:factId:revision`), контракты финальности источников, воспроизводимые агрегаты (`usage.aggregate.v1`).
  - `billium-rating`: версионированные прайсы и тиры (вкл. `per_unit@2` для `ControLLM` overage и tiered MoR для `RegHub`), `commitment_term`, proration (строго `RationalRate` + `RoundingMode` + `MoneyAllocation`), `tax_snapshot`, прогоны тарификации (`rating_run` → `rated_basis` / `rated_line`) и ретро-коррекции (`rating.correction.applied.v1`).
  - `billium-schedule`: коммерческие периоды (`servicePeriod`, `paidThroughPeriod`), котировки, ревизии расписаний, идемпотентные occurrences (`occurrence.ensure.v1/v2`, `occurrence.no_charge.v1`), поправки и коррекции → выпуск `obligation.prepare` в `billium-ledger`.
- **Phase 04 — Legal Documents & Closing Numbering (`billium-documents`):**
  - Профили документов, финализация, серии и беспробельная нумерация (`document_number_journal`), выпуск юридических документов (`document_legal` с 64-битным строковым `billiumLegalDocId`), строки кредит-нот, SPI-порты `DocumentRenderer` / `DocumentStorage` / `DocumentDelivery` / `TaxSnapshotPort`, отслеживание доставки.
- **Phase 05 — Payment & 54-FZ Fiscal Execution SPI (`billium-execution`) + Dunning/Collection (`billium-collection`):**
  - `billium-execution`: неймспейсы/мерчанты/ревизии кредов, admission + capacity/reservation, `execute/authorize/capture/void_authorization/refund/cancel/find`, `PaymentDriver` SPI, `CallbackCustody` + `ProviderEvidence` + `EvidenceReducer`, certified absence, сверка с провайдером (`reconciliation_run`), выпуск `payment.effect.outcome.v1` и `payment.observation.v1` в `billium-ledger`.
  - 54-ФЗ Фискальная оркестрация (`FiscalOrchestrator`, `FiscalDriver` SPI, `fiscal_policy`, `fiscal_intent`, `fiscal_evidence`, `fiscal_projection`, claim due lookups, коррекции, callback ingest — строго по подтверждённым фактическим денежным эффектам).
  - `billium-collection`: `CollectionConsentGuard`, политики/кейсы dunning (`dunning_policy`, `dunning_case`, `step`), `dispatch_permit`, уведомления (`CollectionNotificationPort`), ручные интервенции (`collection.execute.v1`).
- **Phase 06 — Native FinBridge Producer & Account 62 Reconciliation (`billium-finbridge`):**
  - Закрытие разрыва PHP `AccountingFactMapper`! Нативная транзакционная проекция всех **10 закрытых фактов** `billium.accounting.fact.v1` (`specRevision IN ('2026-10', '2026-12', '2027-01')`, `additionalProperties: false`, 0 счетов ГК).
  - Побайтовая реализация 3 хешей (`sourceFactRef`, `digest`, `economicContentSha256`) со 100% прохождением `JCS-FINBRIDGE-SOURCE-FACT-REF-009` (`redeliveredAtCursor99012`, `conflictingPayloadSameFactRefAtCursor99013`).
  - Поддержка `settledAdvanceRefs` (строка `5б`), `revenueRecognitionPolicy` (`IMMEDIATE_ON_ISSUE` | `UPFRONT_ACT_DEFERRED_98_01`), `servicePeriod`, `taxContext`, `billiumLegalDocId`, `originalFactRef` (обязателен для `credit_note.issued` и `refund.succeeded`).
  - Монотонный курсор экспорта, Wakeup push (`Ed25519(JCS)`), Pull + Ack, Air-Gap `.jcs.ndjson` экспорт и детерминированный снимок сверки **`billium.reconciliation.subledger_balance.v1`** на любом `atCursorSeq` (для `Delta_62_01 === 0` и `Delta_62_02 === 0` в `AiFina P9.1`).
- **Phase 07 — OpenAPI 3.1 HTTP Server (`billium-api`, `billium-server`) & Thin Laravel Bridge (`bridges/billium-laravel`):**
  - `billium-api` (`Axum 0.8.9` + `utoipa 6.0` + `utoipa-axum 0.3`): все 24+ маршрута Billium v1 (`/billium/live`, `/billium/ready`, `/billium/v1/capabilities[/v2]`, `/billium/v1/sellers/{sellerRef}/*`) + совместимые FinBridge маршруты (`/api/v1/aifina/facts`, `/api/v1/aifina/cursors/ack`, `/api/v1/aifina/reconciliation/account-62`) + генерация `contracts/openapi/billium-v1.openapi.json`.
  - 9-барьерный middleware (`scan_json_strict`, лимиты `maxBodyBytes`/`maxDepth`, проверка `X-Axioma-Wire-Signature` `Ed25519(JCS)`, `Idempotency-Key` parity, маскирование чужого продавца `billium.reference.unknown -> 403 billium.auth.denied`, `TenantTx` admission).
  - `billium-server`: единый Rust-бинарник (HTTP API + outbox/feed relay + execution/fiscal/dunning/finbridge workers + graceful shutdown + OpenTelemetry/tracing).
  - `bridges/billium-laravel` (PHP 8.6 / Laravel 13, Composer): строго тонкий пакет (`0%` бизнес-логики) — типизированный OpenAPI 3.1 клиент, `Ed25519(JCS)` signer/verifier, RFC 9457 `ProblemException`, `BilliumServiceProvider`, проброс хостовых `PaymentDriver`/`FiscalDriver`/`DocumentRenderer`/`CollectionConsentGuard` через подписанный SPI-callback протокол, автоматический архитектурный тест в PHPUnit/PHPStan на `0` float / `0` SQL к `billium_*` / `0` расчётной логики.
- **Phase 08 — Full Conformance, Import/Migration from PHP Billium & GA Release Gate:**
  - Инструмент/конвейер бесшовного импорта/миграции исторических данных из PHP Billium PG 19 (152 таблицы → чистая схема `billium-rust`) с проверкой балансовых инвариантов `Δ === 0`.
  - Кросс-контурный E2E тест паритета с контрактом `AiFina P9.1` (прогон всех 10 фактов `E2E-21`, карантин `F14`, сверка счёта `62` `Δ === 0`, 440 RFC 8785 JCS векторов + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`).
  - GA Release Gate (OCI-образ, SBOM, double-review gate `codex/gpt-6.2-astra (xhigh)` + `agy/gemini-4-carbon-medium (:ro)`).

===============================================================================
4. ОБЯЗАТЕЛЬНАЯ СТРУКТУРА КАЖДОЙ КАРТОЧКИ И АРТЕФАКТОВ ПЛАНА
===============================================================================
Создай в репозитории `/home/vostrikov/projects/packages/billium-rust` следующие артефакты:
1. **`plan/README.md`** — мастер-индекс плана, диаграмма DAG крейтов и фаз (Mermaid `flowchart LR`), карта соответствия `8 PHP модулей (152 таблицы)` → `Rust крейты + консолидированная схема PG 19`, профили `M1-Core` и `GA`.
2. **`plan/specs/09-clean-hexagonal-and-shared-primitives.md`** — адаптированный для `billium-rust` стандарт 4-слойной Clean/Hexagonal архитектуры (`domain / ports / application / adapters`) и стартовый каталог обязательного переиспользования (`§2`), ссылающийся на паритет с `aifina-core`.
3. **`plan/phases/phase-00-*` .. `plan/phases/phase-0N-*`:**
   - В каждой папке фазы: **`PHASE.md`** (цели, граф карточек, Phase GREEN гейт с полным `--workspace`) и файлы карточек **`P<phase>.<num>-<kebab-domain-slug>.md`**.
   - **Каждая карточка обязана содержать:**
     - Таблицу метаданных (`Task ID`, `Phase`, `Crates / Paths`, `Dependencies`, `Execution Profile`, `Context Scout = agy/gemini-4-hydrogen-low`, `Executor` и `Independent Reviewer` строго по Парам A/B без `Hydrogen` в Stage 1).
     - **`## Slice Classification & ## Slice Manifest`** (для каждой карточки с оценкой `> 2,200` Rust LOC, `>= 3` подсистем или Rust + Thin Laravel Bridge — обязательно разбить на `a / b [/ c]` по `Pattern 1 / 2 / 3` с таблицей `Slice | Pattern | Executor | Reviewer | Max Added Rust LOC | Scope | Gate Cmd` и `Zero-Stub Slice Boundary Law`!).
     - **`## 1. Minimal Starting Reads`** (точные ссылки на `plan/00-ARCHITECTURE-BOUNDARY.md`, `plan/materials/*`, `plan/specs/09-*`).
     - **`## 2. Locked Write Set & Mandatory Reuse Manifest`** (разделённый на `§2a / §2b` для `SLICE`, явная таблица `Reuse Manifest` со ссылками на `billium-core` / `aifina-core` паритет и `billium-testkit`, список «Do NOT Re-Implement», жёсткая секция `Forbidden`, лимит `<= 450 LOC`/файл).
     - **`## 3. Step-by-Step Mechanical Instructions`** (точная 4-слойная раскладка `domain / ports / application / adapters`, PG 19 `TenantTx` + Paired `FORCE RLS`, транзакционные границы, error precedence, отсутствие заглушек).
     - **`## 4. Mandatory Unit, Property, Golden & PG 19 Tests`** (90% быстрых unit/proptest `< 2s` + PG 19 `OnceLock` restart/RLS/idempotency; **0 mutation tests**!).
     - **`## 5. Executable Acceptance Gate Commands`** (разделённый на `§5a / §5b` для `SLICE`, использующий `tools/bin/card-gate.sh -p <touched_crates> --max-added-loc <N>`).
     - **`## 6. Shared Verification Checklist (Two-Pass v3.0)`** — строго пронумерованный чек-лист с явным разделением на **`§6-PASS1` (`FAST_CORE`, `< 5s` unit/smoke, 0 stubs, 100% L0)** и **`§6-PASS2` (`DEEP_HARDEN`, PG 19 restart/RLS/concurrency/golden)** (и с суффиксами `6a.1..` / `6b.1..` для `SLICE`, `union(§6a, §6b) == §6`).
4. **Обнови `§2` в `plan/EXECUTION-ROSTER-AND-ORCHESTRATOR-PROMPT.md`** — впиши полную итоговую матрицу маршрутизации всех карточек `Phase 00 .. Phase 0N` с зависимостями, профилями, `SINGLE`/`SLICE` и назначениями Пар A/B.
5. **Создай чистые стартовые трекеры** `PROGRESS.md` (таблица всех карточек/слайсов со статусом `[PENDING]` и колонкой бейджа `[PASS-1: CORE]` / `[PASS-2: HARDENED]`) и `TECH_DEBT.md` (шаблон секций `[PASS-2]` и общих `NOTE`).

===============================================================================
5. ПРОВЕРКА ПЕРЕД ЗАВЕРШЕНИЕМ
===============================================================================
Перед тем как сдать план, проверь:
1. Ни одна карточка не нарушает `AGENTS.md` и `plan/00-ARCHITECTURE-BOUNDARY.md` (`0` float, `0` GL счетов, `0` общей БД с `aifina`, `0` mutation tests, `0` `Hydrogen` в Stage 1, `0%` логики в `bridges/billium-laravel`).
2. Все 8 модулей PHP Billium (152 таблицы), 24 host-порта, 24 HTTP-маршрута, 30 кодов `ProblemCode`, 10 фактов `billium.accounting.fact.v1`, 3 хеша (`sourceFactRef`, `digest`, `economicContentSha256`), `settledAdvanceRefs` (строка `5б`), РБП `98.01`, сверка счёта `62` (`billium.reconciliation.subledger_balance.v1`), `payment.observation.v1` и 54-ФЗ фискальная оркестрация покрыты без единого пробела.
3. Все внутренние ссылки между `plan/README.md`, `EXECUTION-ROSTER-AND-ORCHESTRATOR-PROMPT.md`, `PHASE.md` и карточками `P*.md` указывают на реально созданные файлы.
4. В конце выведи краткую сводку: число фаз, число карточек (и слайсов), покрытие 8 PHP-модулей и готовность к запуску `P0.1` в режиме `PASS-1`.
```

## Важное правило именования
- `billium-rust` — только временное название репозитория. Все внутренние Rust-крейты (`billium-*`), PHP/Laravel namespace (`Billium\...`), пакеты и wire-контракты строго используют **`billium` / `Billium`** (никогда `billium_rust`).
