# 03 — Контракты `aifina-licensing`, `Tariffler` и `ControLLM` (связь с биллингом `billium-rust`)

> **Источники:**
> - `/home/vostrikov/projects/aifina/crates/aifina-rs/crates/aifina-licensing/src/envelope_types.rs`
> - `/home/vostrikov/projects/aifina/plan/specs/access/03-3plane-licensing-tariffler-slots-and-quotas.md` (полная копия в [`aifina/03-3plane-licensing-tariffler-slots-and-quotas.md`](aifina/03-3plane-licensing-tariffler-slots-and-quotas.md))

---

## 1. Роль `billium-rust` в трёхплоскостной модели лицензирования Axioma

В экосистеме Axioma права доступа компилируются в самодостаточный Ed25519(JCS)-конверт **`.axlic` (`AxiomaEntitlementEnvelopeV1`)** из трёх плоскостей:
- **Plane A (`PlaneAInstanceV1`):** контур развёртывания (`standalone_solo`, `smb_team`, `corp_holding`, `partner_b2b2c`, `onprem_enterprise`), режим лицензии (`perpetual`, `annual_subscription`, `monthly_cloud_slice`, `partner_wholesale_pool`), `paidThroughPeriod`, `graceDays`, `3/5` HW binding.
- **Plane B (`PlaneBRegcontentV1`):** подписка на каналы Regulatory Cloud (`.atcp` v2) и квота ТКС (`INV-REGC-9` — установленные пакеты работают бессрочно после окончания подписки).
- **Plane C (`PlaneCTarifflerV1`):** коммерческая матрица слотов и квот (`Tariffler`), напрямую опирающаяся на биллинг и тарификацию `billium-rust`.

`billium-rust` **НЕ выпускает** файлы `.axlic` и **НЕ реализует** `EntitlementStateMachine` — это зона `apps/control-plane` и `aifina-licensing`. Однако `billium-rust` является **коммерческим и расчётным движком**, который обслуживает подписки, расписания, usage-квоты, overage и гибридное финансирование для Plane C.

---

## 2. Структуры Plane C (`aifina-licensing::envelope_types`)

```rust
pub enum FundingMode {
    Direct,                 // Оплата клиентом или оптовым партнёром L0 (бухфирма)
    SelfPay,                // Самостоятельная оплата конечным клиентом L1
    HybridPartnerSponsored, // Базовый слот оплачивает L0, аддоны/токены — L1
}

pub struct PlaneCQuotasV1 {
    pub max_active_orgs: u32,
    pub max_concurrent_seats: u32,
    pub max_storage_bytes: String,        // десятичная строка
    pub monthly_ai_credits_minor: String, // минорные единицы строкой
}

pub struct PlaneCTarifflerV1 {
    pub assignment_revision_id: String,   // trf_rev_...
    pub tariffler_policy_epoch: i64,
    pub funding_mode: FundingMode,
    pub active_slots: BTreeSet<String>,   // app:accounting, conf:*, addon:*, reghub:plg_*
    pub slot_paid_through: Option<BTreeMap<String, String>>, // YYYY-MM
    pub airgap_local_ai_ed25519_pub: Option<String>,
    pub quotas: PlaneCQuotasV1,
}
```

---

## 3. Конкретные требования экосистемы к `billium-rust`

1. **Гибридное финансирование (`Direct` / `SelfPay` / `HybridPartnerSponsored`):**
   - Поддержка разных плательщиков (`buyerPartyRef` / `sellerRef`) для базовой подписки (`L0` бухфирма) и дочерних аддонов/overage (`L1` конечный клиент) без смешивания их AR-обязательств.
2. **Поддержка `paidThroughPeriod` (`YYYY-MM`) и этического закона `INV-BILL-2`:**
   - Модуль `billium-schedule` и `billium-ledger` детерминированно фиксируют оплаченный коммерческий период (`servicePeriod { startDate, endDate }`) и передают его в `billium.accounting.fact.v1` (для `UPFRONT_ACT_DEFERRED_98_01` и для расчёта `paidThroughPeriod` / `slotPaidThrough` в Control Plane).
3. **Тарификация AI-токенов / STT / OCR (`ControLLM` overage):**
   - Поддержка в `GET /billium/v1/capabilities/v2` стратегии тарификации **`per_unit@2`** (и целочисленного учёта токенов/миллисекунд/страниц `usage.fact.v2`, инвариант `BC-ENV-45`) для проверки `CapabilitiesNegotiator.checkTokenOverage` перед платным overage сверх гранта `monthlyAiCreditsMinor`.
   - `ControLLM` ведёт свой двухфазный журнал квот `RESERVE -> SETTLE | EXPIRE_RELEASE`, а подтверждённый платный overage поступает в `billium-usage` → `billium-rating` → `billium-ledger` как точные целочисленные факты потребления (`0` float).
4. **Модель MoR для маркетплейса расширений `RegHub` (`ADR-070`):**
   - Поддержка многоступенчатой (tiered) тарификации и сплита/комиссий партнёра (`0%` комиссии до `1 млн ₽` выручки партнёра и `15%` свыше) средствами версионированных `billium-rating` тиров (`billium_rating_price_tier`) без хардкода в ядре.
