# 00 — Строгая архитектурная граница: `billium-rust` ↔ `aifina` и Thin Laravel Bridge

> **Статус:** `Normative L0 Boundary Contract (Precedence Law)`
> **Репозитории:**
> - **`axiomasoft/billium-rust`** (`/home/vostrikov/projects/packages/billium-rust`) — Rust Billing Core + OpenAPI 3.1 HTTP Server + Thin Laravel Bridge (`bridges/billium-laravel`)
> - **`axiomasoft/aifina`** (`/home/vostrikov/projects/aifina`) — AiFina 2.0 (Главная книга, Налоги РФ/`.atcp` v2, 1С миграция, Казначейство, ЮЗЭДО, Отчётность)
> - **Источник доменной модели:** PHP/Laravel пакет `/home/vostrikov/projects/packages/billium` (8 модулей, 153 таблицы PG 19, 34 миграции на зафиксированном SHA `a3910f4`)

---

## 1. Разделение владения доменами (`Hard Domain Fence`)

Ни одна из систем не дублирует ответственности другой. Вся операционная биллинговая математика и AR-субкнига живут в `billium-rust`; вся бухгалтерская Главная книга, план счетов, налоговые регистры и казначейство — в `aifina`.

| Контур / Ответственность | Владелец: `billium-rust` (Billing Core) | Владелец: `aifina` (GL / Accounting / Tax) | Запрещено на границе |
| :--- | :---: | :---: | :--- |
| **AR-субкнига (обязательства, счета, кредит-ноты, платежи, аллокации, расхождения)** | **100% владелец** (`billium-ledger`) | Читает только факты через `aifina-bridges` | `0` прямого SQL между БД |
| **Usage → Rating → Schedule (тарификация, подписки, периоды, коррекции, overage)** | **100% владелец** (`billium-usage`, `billium-rating`, `billium-schedule`) | Потребляет итоги/факты и квоты через контракты | `0` дублирования движков тарификации в `aifina` |
| **Закрывающие биллинговые документы и нумерация (`billium-documents`)** | **100% владелец** (профили, серии, `billiumLegalDocId`, рендер-порты) | Регистрирует юридическую первичку УПД `5.03` / УКД `5.02` и архив 402-ФЗ | `billium-rust` не формирует XSD ФНС и книги НДС |
| **Payment & 54-FZ Fiscal Execution SPI (`billium-execution`)** | **100% владелец** (intent/attempt/capacity/reservation, callback custody, 54-ФЗ фискальная оркестрация, `payment.observation.v1`) | Получает только подтверждённые факты `payment.captured` / `refund.succeeded` / `exposure.*` | `aifina` не вызывает платёжных провайдеров напрямую за биллинг |
| **Взыскание и Dunning (`billium-collection`)** | **100% владелец** (consent guards, dunning cases/steps, permits, уведомления) | Не участвует | — |
| **Главная книга (РСБУ / НУ / МСФО / УУ), План счетов 94н (`62.01`, `62.02`, `76.АВ`, `98.01`, `007`)** | **Запрещено (`0` счетов ГК!)** | **100% владелец** (`aifina-ledger`) | `debitAccount`, `creditAccount`, `rsbuAccount` запрещены на wire |
| **Налоговый движок (`.atcp` v2, НДС 22%/20%/10%/7%/5%, УСН, КУДиР, ПБУ 18/22, `VatLotTracker`)** | **Только подсказки `taxContext` (`taxabilityClass`, `priceIncludesVat`, `vatRateCode`)** | **100% владелец** (`aifina-tax` + `packs/ru`) | `billium-rust` не считает налоговые декларации и не держит `.atcp` |
| **Банк-клиент OpenAPI, Казначейство, 1С миграция, ЕНС `68.90`, ЮЗЭДО** | **Запрещено** | **100% владелец** (`aifina-treasury`, `aifina-migration`, `packs/ru/connector`) | — |
| **OpenAPI 3.1 HTTP API + Thin Laravel Bridge (`bridges/billium-laravel`)** | **100% владелец** (`billium-api`, `billium-server`, `bridges/billium-laravel`) | Не участвует | `0%` бизнес-логики и `0%` прямых SQL-запросов к БД биллинга в PHP |

---

## 2. Нулевая общая БД (`Zero Shared Database Law`)

1. `billium-rust` владеет **собственной базой / схемой PostgreSQL 19** (`billium-store-pg`, роль `billium_app`, Paired `ENABLE + FORCE ROW LEVEL SECURITY`, 1-RTT `TenantTx` GUC prologue).
2. `aifina` владеет **собственной базой PostgreSQL 19** (и локальной SQLite3MC).
3. **Прямые cross-DB `SELECT`/`INSERT`/`JOIN`, Foreign Data Wrappers (`postgres_fdw`) и разделяемые таблицы между `billium-rust` и `aifina` КАТЕГОРИЧЕСКИ ЗАПРЕЩЕНЫ.**
4. Хостовое Laravel-приложение (например, `FlexCRM`, биллинг-портал, коммерческий бэкенд) **также не читает и не пишет напрямую в таблицы `billium_*`** — всё взаимодействие идёт исключительно через OpenAPI 3.1 HTTP API `billium-server` (через тонкий клиент `bridges/billium-laravel`) и подписанные события Transactional Outbox / Feed.

---

## 3. Канонические межсистемные швы (`Ed25519(JCS)`)

Все внешние швы `billium-rust` канонизируются строго по **RFC 8785 JCS** (`serde_json_canonicalizer =0.4.1`, `serde_jcs 0.1` запрещён; 440 тест-векторов + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`), используют строгие **UTC `'Z'`** временные метки (`jiff 0.2`, без `+03:00`/`+00:00`) и подписываются заголовком:

```text
X-Axioma-Wire-Signature: ed25519;kid=<key_id>;sig=<base64url>
```

### 3.1 Шов FinBridge: `billium-rust` → `aifina` (`crates/aifina-bridges`)

| Артефакт / Эндпоинт | Направление | Контракт и инварианты |
| :--- | :--- | :--- |
| **`billium.accounting.fact.v1`** | `billium-rust` → `aifina` (Pull + Wakeup + Air-Gap `.jcs.ndjson`) | Строго 10 типов фактов AR-субкниги: `payment.captured`, `refund.succeeded`, `invoice.issued`, `credit_note.issued`, `write_off.recorded`, `allocation.applied`, `allocation.reversed`, `exposure.over_refund`, `exposure.over_capture`, `exposure.discrepancy`. `additionalProperties: false`, `0` счетов ГК, `specRevision IN ('2026-10', '2026-12', '2027-01')`. |
| **`sourceFactRef`** | Вычисляется в `billium-rust`, перепроверяется в `aifina` | `"sha256:" + sha256_hex(JCS({aggregateRef, environment, factType, installationRef, revision, sellerRef}))` — не зависит от транспортного `cursorSeq`. |
| **`digest`** | Вычисляется в `billium-rust`, перепроверяется в `aifina` | `"sha256:" + sha256_hex(JCS(envelopeWithoutRootDigest))`. |
| **`economicContentSha256`** | Вычисляется на обеих сторонах по белому списку | Исключает `schema`, `specRevision`, `cursorSeq`, `occurredAt`, `sourceFactRef`, `digest`; нормализует `money` в `{currency, minorUnits}` (ISO 4217 `i64` строкой), даты в `YYYY-MM-DD`, сортирует `advancePaymentRefs` и `settledAdvanceRefs` по UTF-16 JCS. Одинаковый `sourceFactRef` + тот же `economicContentSha256` → `noopAlreadyApplied`; отличающийся → карантин `PAYLOAD_CONFLICT_SAME_FACT_REF`. |
| **Pull / Ack / Wakeup API** | `billium-rust` (Producer) ↔ `aifina` (Consumer) | Wakeup `POST /api/v1/seams/finbridge/wakeup` → Pull `GET /api/v1/aifina/facts?afterCursor=<seq>&limit=<N>` (или продуктово-нейтральный алиас `/billium/v1/sellers/{sellerRef}/accounting/facts`) → Ack `POST /api/v1/aifina/cursors/ack`. |
| **`billium.reconciliation.subledger_balance.v1`** | `billium-rust` → `aifina` | Снимок сверки на водяном знаке `atCursorSeq`: `{openReceivablesMinor, unappliedCashMinor, openExposuresMinor, currency, digest}` для проверки `Delta_62_01 === 0` и `Delta_62_02 === 0` в `aifina`. |

### 3.2 Шов платёжных наблюдений: `payment.observation.v1`

- Внутри `billium-rust`: модуль `billium-execution` эмитирует `payment.observation.v1` (и `payment.effect.outcome.v1`) в `billium-ledger` через транзакционный outbox/inbox и приёмник наблюдений (`ObservationApplier`), поддерживая режим `embedded` / `ledger-only` (внешний исполнитель передаёт `payment.observation.v1` по `POST /billium/v1/sellers/{sellerRef}/observations` с подписью `Ed25519(JCS)`).
- Наблюдения несут накопительные итоги (`requested`, `authorizedTotal`, `capturedTotal`, `refundedTotal`), `sourceAuthority`, `sourceLineage`, `partitionRef`, `sourceSequence`, `evidenceRef` и опциональный `discrepancy`; при разрыве последовательности или ожидании зависимости возвращается HTTP `202` (`ledger.observation_custody.v1`) без потери факта.

### 3.3 Шов с `Tariffler` / `aifina-licensing` / `ControLLM`

- `billium-rust` остаётся **продуктово-нейтральным** (0 упоминаний `aifina` в wire-схемах и публичных контрактах, `ADR-008`).
- Поддерживает `GET /billium/v1/capabilities` и `GET /billium/v1/capabilities/v2` (вкл. стратегию `per_unit@2` для токен-overage `ControLLM` и `CapabilitiesNegotiator.checkTokenOverage`), а также `usage.fact.v1` / `usage.fact.v2` с точными целыми количествами (`BC-ENV-45`).
- Оплата коммерческих слотов `Tariffler` (`PlaneCTarifflerV1`, `direct` / `self_pay` / `hybrid_partner_sponsored`) и квот `ControLLM` проходит через стандартные обязательства, расписания и платежи `billium-rust`; выпуск `.axlic` остаётся в Control Plane / `aifina-licensing`.

---

## 4. Общие L0-примитивы с `AiFina 2.0` (`100% Wire & Semantic Parity`)

| Примитив | Спецификация (`billium-rust` === `aifina-core`) |
| :--- | :--- |
| **Деньги (внутренний/канонический формат)** | `Money { minor: i64, currency: CurrencyCode }` / `WireMoney { currency, minor }` (`{"currency":"RUB","minor":"1250050"}`); `0` `f32`/`f64`. На `MoneyWire` (FinBridge/Billium v1) — строгая конвертация `minor <-> amount` по экспоненте ISO 4217 без `+0` и `-0.00`. |
| **Округление и распределение** | `RationalRate (num, den)` + явный `RoundingMode` (без `Default`) + `MoneyAllocation` (метод наибольших остатков Хамильтона). |
| **Идентификаторы** | `PrefixedUlid` (`^[a-z]{3,4}_[0-7][0-9A-HJKMNP-TV-Z]{25}$`, `TEXT COLLATE "C"`). Для legacy `BIGINT` (`billiumLegalDocId`, `cursorSeq`) на JSON wire — строго десятичная строка `^[1-9][0-9]{0,18}$`. |
| **Время** | `jiff 0.2` (`chrono` запрещён), строгий формат `UTC Z`, `BusinessDate` (`YYYY-MM-DD`), `DateRange`. |
| **Канонизация и подписи** | `serde_json_canonicalizer =0.4.1` (RFC 8785 JCS, 440 векторов, `serde_jcs 0.1` запрещён) + `scan_json_strict` + `ed25519-dalek 2.1`. |
| **Ошибки** | RFC 9457 `ProblemDetails` (`application/problem+json`) с полями `type`, `title`, `status`, `detail`, `code`, `category`, `retryable`, `sameKey`, `receipt`, `hint`, `violations`. |
| **Стек Rust** | Rust Edition 2024, `rustc >= 1.99.1`, `#![forbid(unsafe_code)]` в доменных крейтах, `sqlx 0.9.1`, `sea-query 1.0.2`, `axum 0.8.9`, `utoipa 6.0` + `utoipa-axum 0.3`. |

---

## 5. Контракт тонкого Laravel-моста (`bridges/billium-laravel`)

`bridges/billium-laravel` — единственный PHP (`>=8.4 <8.7`, целевая линия 8.4–8.6) / Laravel `^13.0` пакет в репозитории. Его роль строго ограничена тонким прокси/адаптером:
1. **Разрешено:**
   - Типизированный HTTP-клиент к OpenAPI 3.1 эндпоинтам `billium-server` (idempotency headers, RFC 9457 `ProblemException` decoding, retry/backoff только для `retryable: true`).
   - Верификация и подписание `X-Axioma-Wire-Signature` (`Ed25519(JCS)`) на входящих webhook/outbox и исходящих SPI-вызовах.
   - Тонкие Laravel-адаптеры host-портов (например, аутентификация/авторизация хоста, проброс локальных платёжных/фискальных драйверов хоста через SPI-callback HTTP endpoints, маршрутизация webhook'ов провайдеров в `billium-server`, ServiceProvider + `config/billium.php`).
2. **Категорически запрещено (`0%` бизнес-логики):**
   - Любая денежная, процентная, proration, rating, allocation или налоговая математика.
   - Любые конечные автоматы статусов счетов, платежей, возвратов, dunning или фискальных интентов.
   - Любые Eloquent-модели, миграции или прямые SQL-запросы к таблицам `billium_*`.
   - Любые `float` для денежных сумм.

---

## 6. Правило чистоты наименований (`ADR-008`)

- Публичные JSON-схемы (`billium.accounting.fact.v1`, `billium.reconciliation.subledger_balance.v1`, `payment.observation.v1`), OpenAPI-контракты и доменные крейты `billium-core` / `billium-ledger` / `billium-finbridge` **не содержат жёсткой привязки к продуктовым именам потребителей** в `$id` схем (`urn:billium:spec:2027-01:accounting/fact.v1.json`) и в доменных структурах.
- Специфичные алиасы маршрутов FinBridge (`/api/v1/aifina/facts`, `/api/v1/aifina/cursors/ack`, `/api/v1/aifina/reconciliation/account-62`) допускаются строго на уровне HTTP-роутера `billium-api` как совместимые endpoint-биндинги к общему `FinBridgeExportService`.
