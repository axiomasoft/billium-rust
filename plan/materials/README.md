# Исходные материалы (`plan/materials/`)

Эта папка содержит все верифицированные первоисточники для детализации плана `Phase 00..Phase 0N` репозитория **`axiomasoft/billium-rust`**.

## Структура материалов

| Файл | Назначение и источник |
| :--- | :--- |
| [`01-php-billium-inventory.md`](01-php-billium-inventory.md) | Исходная инвентаризация PHP/Laravel пакета `/home/vostrikov/projects/packages/billium` (первичный снимок 152 таблицы; актуальный закреплённый эталон на `a3910f4` в `contracts/reference/billium/` и `plan/source-parity.md` — 8 модулей, **153 таблицы PG 19**, **34 миграции**, **31 ProblemCode**, 24 host-порта) и разрыв `AccountingFactMapper::toFinBridge()` vs канонический `billium.accounting.fact.v1`. |
| [`02-aifina-core-wire-types.md`](02-aifina-core-wire-types.md) | Выписка живых wire-типов и Cargo-пинов из `/home/vostrikov/projects/aifina/crates/aifina-rs/crates/aifina-core/` (`Money`, `WireMoney`, `CurrencyCode`, `RationalRate`, `RoundingMode`, `MoneyAllocation`, `PrefixedUlid`, `Rfc8785Jcs`, `ProblemDetails`, `TenantCtx`, `UnitOfWork`, workspace pins). |
| [`03-aifina-licensing-tariffler-contracts.md`](03-aifina-licensing-tariffler-contracts.md) | Выписка контрактов `aifina-licensing` / `Tariffler` / `ControLLM` (`PlaneCTarifflerV1`, `PlaneCQuotasV1`, `FundingMode`, 5 фаз `EntitlementStateMachine`, `RESERVE -> SETTLE \| EXPIRE_RELEASE`, `per_unit@2` overage, `INV-BILL-2`). |
| [`aifina/P9.1-finbridge-billium-10facts-9801-quarantine-and-acc62-recon.md`](aifina/P9.1-finbridge-billium-10facts-9801-quarantine-and-acc62-recon.md) | Копия карточки `P9.1` из AiFina 2.0 (10 фактов `billium.accounting.fact.v1`, `sourceFactRef`, `economicContentSha256`, `settledAdvanceRefs` строка `5б`, РБП `98.01`, карантин, сверка счёта `62` `Δ === 0`). |
| [`aifina/P0.6-billium-contracts-dart-jcs-22pct-and-5b-prs.md`](aifina/P0.6-billium-contracts-dart-jcs-22pct-and-5b-prs.md) | Копия карточки `P0.6` из AiFina 2.0 (спецификация `0.2.0`/`0.3.0`, продуктовая нейтральность `ADR-008`, `JCS-V1..V8`, `fact.v1.json`, `account_balance.v1.json`). |
| [`aifina/02-ecosystem-seams-finbridge-section.md`](aifina/02-ecosystem-seams-finbridge-section.md) | Выжимка `S03.02 §1–§2` и `ADR-066` из AiFina 2.0: 3-путевая сверка реплеев, матрица 10 фактов, диаграмма Pull+Wakeup+Ack, формулы сверки `Delta_62_01` / `Delta_62_02`. |
| [`aifina/09-clean-hexagonal-and-shared-primitives.md`](aifina/09-clean-hexagonal-and-shared-primitives.md) | Копия эталона 4-слойной Clean/Hexagonal архитектуры и живого каталога переиспользуемых примитивов (`plan/specs/v2/09` из AiFina 2.0). |
| [`aifina/03-3plane-licensing-tariffler-slots-and-quotas.md`](aifina/03-3plane-licensing-tariffler-slots-and-quotas.md) | Полная спецификация 3-плоскостного лицензирования `.axlic`, слотов `Tariffler` и квот `ControLLM` из AiFina 2.0. |
| [`schemas/finbridge-accounting-fact.v1.schema.json`](schemas/finbridge-accounting-fact.v1.schema.json) | Эталонная JSON Schema Draft 2020-12 `billium.accounting.fact.v1` (AiFina). |
| [`schemas/billium-accounting-fact.v1.schema.json`](schemas/billium-accounting-fact.v1.schema.json) | Продуктово-нейтральная JSON Schema Draft 2020-12 `urn:billium:spec:2027-01:accounting/fact.v1.json` (Billium `0.3.0`). |
| [`schemas/billium-reconciliation-account-balance.v1.schema.json`](schemas/billium-reconciliation-account-balance.v1.schema.json) | JSON Schema `billium.reconciliation.subledger_balance.v1` (Billium `0.3.0`). |
| [`schemas/billium-payment-observation.v1.schema.json`](schemas/billium-payment-observation.v1.schema.json) | JSON Schema `payment.observation.v1` (Billium `0.3.0`). |
| [`schemas/rfc8785-jcs-and-source-fact-ref-vectors.json`](schemas/rfc8785-jcs-and-source-fact-ref-vectors.json) | Кросс-языковые золотые векторы RFC 8785 JCS + `JCS-FINBRIDGE-SOURCE-FACT-REF-009` (вкл. `redeliveredAtCursor99012` и `conflictingPayloadSameFactRefAtCursor99013`). |
