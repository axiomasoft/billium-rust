# 01 — Инвентаризация существующего PHP/Laravel пакета `billium`

> **Исходный репозиторий:** `/home/vostrikov/projects/packages/billium` (`PHP 8.6+`, `Laravel 13`, `PostgreSQL 19+`)
> **Спецификации-источники:** `specs/modules.json`, `specs/versions/{0.1.0,0.2.0,0.3.0}/`, `docs/contracts/server-api-v1.md`, `packages/core/modules/*`, `packages/contracts`, `packages/server`.

---

## 1. Общая структура и 4 профиля композиции

Пакет состоит из 5 подпакетов (`packages/contracts`, `packages/contracts-dart`, `packages/core`, `packages/server`, `packages/testkit`) и **8 доменных модулей** в `packages/core/modules/`, владеющих **152 таблицами PostgreSQL** (31 миграция в 8 потоках; `151` прикладная + `1` мета-таблица состояния/маршрутизации в разных подсчётах — точный реестр в `specs/modules.json` содержит ровно **152** таблицы).

Поддерживаются 4 профиля развёртывания (`compositions`):
1. **`embedded-commerz`:** `platform (M)`, `ledger (M)`, опционально `usage/rating/schedule/documents`, запрещены `execution (X)` и `collection (X)` — внешний исполнитель передаёт `payment.observation.v1`.
2. **`standalone-billium`:** `platform (M)`, `ledger (M)`, опционально все остальные 6 модулей; HTTP-сервер выключен (`server: X`).
3. **`remote-billium`:** `platform (M)`, `ledger (M)`, `execution (M)`, `server (M)`, опционально `usage/rating/schedule/documents/collection`.
4. **`ledger-only`:** `platform (M)`, `ledger (M)`, `server (M)`, опционально `usage/rating/schedule/documents`, запрещены `execution (X)` и `collection (X)`.

---

## 2. Инвентаризация 8 модулей и 152 таблиц PostgreSQL

| № | Модуль | Таблиц | Миграций (версия) | Зависимости модулей | Обязательные / опциональные Host Ports | Ключевая доменная зона |
|---:|---|---:|---:|---|---|---|
| 1 | **`platform`** | 31 | 4 (`v4`) | `—` | Req: `FinancialAuthorityEvidence`<br>Opt: `EventPublisher` | Идемпотентность (`billium_idempotency_receipt`), финансовые сессии и `money_commit_log`, outbox/watermark/deliveries/commands, feed subscriptions/leases/bootstrap/partitions, inbox + conflicts, observation scopes, import staging (`batch/record/mapping/receipt`), authority routing & intent bindings, `AccountingFactMapper`. |
| 2 | **`ledger`** | 21 | 5 (`v5`) | `platform` | Req: `AuthContext`, `SellerContext`, `AuthorizationVerdict`, `FinancialSessionAdmission` | **AR-субкнига:** `invoice`, `invoice_line`, `obligation`, `adjustment`, `credit_note`, `customer_credit`, `settlement_intent/target/closure`, `observed_payment` + revisions + owner bindings/proofs, `payment` + revisions, `allocation` + `allocation_receipt`, `ledger_discrepancy`, `observation_park`, `refund_reconcile_progress`. Содержит PG-рутины/гварды на уровне БД. |
| 3 | **`usage`** | 13 | 2 (`v2`) | `platform` | `—` | Приём фактов потребления (`usage.fact.v1/v2`), потоки/метрики (`usage_stream`, `usage_metric`, `usage_fact`), контракты финальности источников (`source_finality_contract`, `source_head`, `source_completeness`), политики и воспроизводимые агрегаты (`aggregation_policy`, `aggregate_series_head`, `aggregate_snapshot`, `member`, `distinct_member`, `reproducibility_event`). |
| 4 | **`rating`** | 13 | 2 (`v2`) | `platform` | `—` | Версионированные прайсы и тиры (`price_publication`, `price_version`, `price_tier`, `commitment_term`), налоговые снапшоты (`rating_tax_snapshot`), прогоны тарификации (`rating_run`, `rated_basis`, `rated_line`, `booking`, `source_frontier`), коррекции тарификации (`rating_correction`, `correction_booking`, внутренняя команда `rating.correction.applied.v1`). |
| 5 | **`schedule`** | 11 | 3 (`v3`) | `platform`, `rating` | `—` | Коммерческие периоды и котировки (`schedule_component`, `schedule_quote`, `schedule_revision`, `schedule_period`), расписания и ревизии (`billing_schedule`, `billing_schedule_revision`), экземпляры начислений (`billing_occurrence`, `occurrence_amendment`, `occurrence_outbox`, `occurrence.no_charge.v1`), коррекции (`correction_head`, `billing_correction`). |
| 6 | **`documents`** | 11 | 6 (`v6`) | `platform`, `ledger` | Req: `DocumentRenderer`<br>Opt: `DocumentStorage`, `DocumentDelivery`, `TaxSnapshotPort` | Профили документов, финализация (`document_finalization`), серии и беспробельная нумерация (`document_series`, `document_number_journal`), юридические документы (`document_legal` — 64-битный `billiumLegalDocId`), рендеринг (`render_request`, `render_blob`), коррекции/строки кредит-нот (`document_correction`, `credit_note_line`), отслеживание доставки (`document_delivery`). |
| 7 | **`execution`** | 35 | 4 (`v4`) | `platform` | Req: `PaymentDrivers`, `WriterAdmission`, `DispatchEgress`, `MerchantCredentials`, `ProviderAbsenceVerifier`, `ExecutionOriginResolver`, `AdapterQualification`, `ExecutionReadiness`<br>Opt: `CallbackPayloadArchive`, `OriginalReplayAuthority`, `OriginalIdentityArchive` | **Платёжный и 54-ФЗ фискальный SPI:** неймспейсы, мерчанты и ревизии кредов (`merchant_revision`, `credential_revision`, `capability_snapshot`), операции/ревизии/бронирование ёмкости (`operation`, `capacity`, `reservation`, `attempt`, `authorization`), аутентичные факты провайдера (`provider_fact`, `provider_evidence`, `provider_identity`, `child_identity`, `certified_absence`), callback custody, сверка с провайдером (`reconciliation_run/binding/page/item/review`, `repair_receipt`), выпуск `payment.observation.v1` (`observation_partition/emission`), **54-ФЗ фискальная оркестрация** (`billium_fiscal_policy`, `billium_fiscal_intent`, `billium_fiscal_evidence`, `billium_fiscal_projection`, `FiscalDriver` / `FiscalOrchestrator`). |
| 8 | **`collection`** | 17 | 5 (`v5`) | `platform`, `ledger`, `execution` | Req: `CollectionConsentGuard`<br>Opt: `CollectionNotificationPort` | Согласия на автосписание (`consent_binding`, `consent_guard`, `guard_tombstone`, `customer_action`, `refund_route`), политики и кейсы взыскания (`dunning_policy`, `recurring_owner`, `dunning_case`, `case_policy_migration`, `step`), авторизация и разрешения на списание (`collection_authorization`, `dispatch_permit`, `no_effect`, `work`), уведомления, host-сигналы и ручные интервенции (`collection.execute.v1`). |
| **ИТОГО** | **8 модулей** | **152** | **31 миграция** | Ациклический граф | **24 порта** (23 host + 1 `PaymentObservationSink` из `execution`) | Полный жизненный цикл биллинга без Главной книги и налоговой отчётности. |

---

## 3. Ключевые потоки данных в PHP Billium

1. **Usage → Rating → Schedule → Ledger (AR Subledger):**
   - `usage.fact.v1/v2` → `usage_aggregate_snapshot` → `rating_run` (`rated_basis` / `rated_line` + `proration` + `commitment_term` + `tax_snapshot`) → `schedule` (`billing_occurrence` / `occurrence.ensure.v1/v2`) → `ledger` (`obligation.prepare.v1`, `invoice.issued`, `credit_note.issued`, `adjustment`).
2. **Execution & 54-FZ Fiscal SPI → Callbacks → `payment.observation.v1` → Ledger Allocation:**
   - Команды `payment.{execute,authorize,capture,void_authorization,refund,cancel}.v1` → admission + capacity reservation → `DispatchEgress` / `PaymentDriver` → `CallbackCustody` + `ProviderEvidence` + `EvidenceReducer` → публикация `payment.effect.outcome.v1` + внутренняя команда `payment.observation.v1` → `ObservationApplier` в `ledger` (или парковка в `billium_observation_park` с HTTP `202 ledger.observation_custody.v1`) → `allocation.applied` / `allocation.reallocate` / `discrepancy.recorded`.
   - Параллельно `FiscalOrchestrator` (`billium_fiscal_*`) подготавливает/диспатчит/сверяет фискальные интенты 54-ФЗ (чеки прихода/возврата/коррекции) строго по подтверждённым фактическим денежным эффектам (`FiscalActualEffect`).
3. **Transactional Outbox, Feed & Bootstrap:**
   - Все публичные события (`billium.event.v1..v4`) пишутся в `billium_outbox_event` с монотонными курсорами, поддержкой `feed/open` → `feed/bootstrap` (snapshot + lease) → `feed/bootstrap/ack` → `feed/read`, ретеншн-политиками (`financial-permanent` vs `operational-floor`) и защитой от разрывов.
4. **HTTP API v1 и каталог `ProblemCode`:**
   - 24 маршрута (`/billium/live`, `/billium/ready`, `/billium/v1/capabilities[/v2]`, `/billium/v1/sellers/{sellerRef}/{payments,operations,obligations,occurrences,collection,observations,usage,allocations,queries,receipts,feed}/*`).
   - 30 стандартизованных RFC 9457 кодов (`billium.*`) с флагами `retryable`, `sameKey` и `receipt` (`none | stored`), плюс маскирование `billium.reference.unknown` в HTTP `403 billium.auth.denied` для защиты от перебора чужих продавцов.

---

## 4. Критический разрыв: текущий PHP `AccountingFactMapper` vs канонический `billium.accounting.fact.v1`

Анализ реального кода `/home/vostrikov/projects/packages/billium/packages/core/modules/platform/src/Internal/Accounting/AccountingFactMapper.php` и `FinBridgeExportEnvelope.php` выявил **конкретный архитектурный разрыв**, который `billium-rust` обязан закрыть нативно с первого дня:

| Аспект | Текущий PHP `AccountingFactMapper::toFinBridge()` | Канонический контракт `billium.accounting.fact.v1` (`P9.1` / `0.3.0`) | Что реализовать в `billium-rust` |
| :--- | :--- | :--- | :--- |
| **Имя схемы и структура конверта** | Возвращает внутренний DTO `finbridge.fact.export.v1` (`schemaVersion`, `factKind`, `category`, `currency`, `amountMinor`, `amountDecimal`, `snapshotDigest`, `exportDigest`, `attributes`). | Закрытая схема `schema: "billium.accounting.fact.v1"` (`additionalProperties: false`), `specRevision IN ('2026-10','2026-12','2027-01')`, `cursorSeq`, `buyerPartyRef`, `billiumLegalDocId`, `contractRef`, `factType`, `aggregateRef`, `revision`, `economicDate`, `occurredAt`, `money: {amount, currency}`, `settlementChannel`, `revenueRecognitionPolicy`, `servicePeriod`, `taxContext`, `advancePaymentRefs`, `settledAdvanceRefs`, `digest`. | Эмитировать **нативно** канонический `billium.accounting.fact.v1` (строго проходящий JSON Schema Draft 2020-12 без промежуточного `FinBridgeExportEnvelope`). |
| **Формула `sourceFactRef` и `originalFactRef`** | Доменный `AccountingFactEnvelope` исторически использовал внутренние `fact:<kind>:<hash>`; docblock `AccountingFactMapper.php` лишь декларирует перевод на `sha256:` без генерации wire-конверта. | `sourceFactRef = "sha256:" + sha256(JCS({aggregateRef, environment, factType, installationRef, revision, sellerRef}))`; `originalFactRef` обязан ссылаться на канонический `sha256:` родителя (обязателен для `credit_note.issued` и `refund.succeeded`). | Вычислять `sourceFactRef` строго по 6-полевому JCS-кортежу и валидировать по `JCS-FINBRIDGE-SOURCE-FACT-REF-009`. |
| **Разделение 3 хешей (`sourceFactRef`, `digest`, `economicContentSha256`)** | Считает только `snapshotDigest` и `exportDigest` над внутренним массивом `FinBridgeExportEnvelope` (нет `cursorSeq` и нет нормализованного `economicContentSha256`). | 1) `sourceFactRef` (идентичность факта); 2) транспортный `digest = sha256(JCS(envelope \ {digest}))`; 3) курсоро-независимый `economicContentSha256` по белому списку (нормализация `money -> {currency, minorUnits}`, сортировка `advancePaymentRefs`/`settledAdvanceRefs` по UTF-16 JCS, исключение `cursorSeq/digest/specRevision/occurredAt`). | Персистить все 3 хеша в outbox-проекции FinBridge, гарантируя 100% совпадение с `rfc8785-jcs-and-source-fact-ref-vectors.json`. |
| **Поля РФ 2026+ / РБП / Строка `5б`** | `settledAdvanceRefs` и `vatRateCode` просто прокидываются как нетипизированные ключи в `attributes[]`; отсутствуют типизированные `taxContext`, `revenueRecognitionPolicy`, `servicePeriod`, `billiumLegalDocId`, `settlementChannel`. | Типизированные поля первого уровня: `settledAdvanceRefs: [{docNo, docDate, vatRateCode, settledGrossMinor, sourceFactRef?}]`, `revenueRecognitionPolicy` (`IMMEDIATE_ON_ISSUE \| UPFRONT_ACT_DEFERRED_98_01 \| NOT_APPLICABLE`), `servicePeriod`, `taxContext` (`taxabilityClass`, `priceIncludesVat`, `vatRateCode`), `billiumLegalDocId` (строка). | Встроить типизированный `FinBridgeFactProjection` напрямую в `billium-finbridge` с проверкой запрета любых GL-ключей. |
| **HTTP Pull / Ack / Wakeup / Сверка 62** | В `packages/server` нет готовых маршрутов экспорта FinBridge (`GET /api/v1/aifina/facts`, `POST /api/v1/aifina/cursors/ack`, `GET /api/v1/aifina/reconciliation/account-62`) и нет таблицы/проекции снимка `billium.reconciliation.subledger_balance.v1`. | Полный цикл: `Ed25519(JCS)` wakeup + курсорный Pull + Ack + снимок сверки AR-субкниги на водяном знаке `atCursorSeq` + офлайн Air-Gap экспорт `.jcs.ndjson`. | Реализовать как первоклассный модуль `billium-finbridge` + маршруты в `billium-api`. |
| **Денежный формат и `occurredAt`** | `FinBridgeExportEnvelope` сериализует `amountMinor` как JSON integer (риск > `2^53 - 1`!) и `occurredAt` с микросекундами. | `cursorSeq`, `billiumLegalDocId`, `settledGrossMinor` — строго десятичные строки; `money.amount` — десятичная строка без `+0`/`-0.00`; `occurredAt` — строгий UTC с `'Z'`. | Вся сериализация через `billium-core` (`scan_json_strict`, I-JSON `±(2^53 - 1)`, `UTC Z`). |

---

## 5. Рекомендации по консолидации при переносе в `billium-rust`

- **Сохранить всю доменную глубину** 8 модулей (особенно инварианты AR-субкниги, capacity/reservation, callback custody, idempotency receipts, usage finality, rating corrections, schedule occurrences, 54-ФЗ фискальную оркестрацию и dunning/consent guards).
- **Упростить и очистить инфраструктурный слой:** заменить Laravel-специфичные миграции, Eloquent/DB-бойлерплейт и PG-процедурные гварды на единую чистую 4-слойную Rust-архитектуру (`domain / ports / application / adapters`) + PG 19 `sqlx 0.9` + `sea-query 1.0.2` + `TenantTx` + Paired `FORCE RLS`, избавившись от избыточной фрагментации таблиц там, где это не нарушает финансовый аудит и инварианты.
- **Вынести PHP-слой в тонкий `bridges/billium-laravel` (`0%` бизнес-логики):** Laravel-хосты получают привычный DI-фасад, OpenAPI-клиент, проверку `Ed25519(JCS)` и SPI-мосты для хостовых платёжных/фискальных/рендер-драйверов без единой строки биллинговой математики в PHP.
