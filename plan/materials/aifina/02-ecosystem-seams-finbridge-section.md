# Выжимка `S03.02 §1–§2` и `ADR-066`: Шов FinBridge (`Billium ↔ AiFina`)

> **Источники в `aifina`:**
> - `plan/specs/contracts/02-ecosystem-seams-finbridge-flexcrm-airesto-agelto.md` (§1–§2)
> - `plan/decisions/10-ecosystem-reghub-verification-and-swarm.md` (`ADR-066`)
> - `plan/examples/schemas/finbridge-accounting-fact.v1.schema.json`
> - `plan/examples/golden-vectors/rfc8785-jcs-and-source-fact-ref-vectors.json`

---

## 1. Четыре общих закона `flex-wire`
1. **Zero Cross-DB SQL:** прямой доступ к чужой БД запрещён; обмен только подписанными конвертами по Pull/Wakeup/Push или Air-Gap `.jcs.ndjson`.
2. **Единый RFC 8785 JCS + `Ed25519(JCS)`:** сортировка ключей по UTF-16 code units, отказ на одиночных суррогатах и `int` вне `±(2^53 - 1)`, заголовок `X-Axioma-Wire-Signature: ed25519;kid=<key_id>;sig=<base64url>`.
3. **Изоляция ID и `ext_identity_alias`:** `billiumLegalDocId` (`BIGINT` строкой) и внешние refs транслируются в `PrefixedUlid` на стороне `AiFina` через `ext_identity_link` / `ext_identity_alias` (`party.merged.v1`).
4. **Ноль счетов ГК на wire:** `Billium` никогда не передаёт номера счетов РСБУ (`62.01`, `90.01`, `76.АВ`) — только экономические факты субкниги AR.

---

## 2. Три обязательных детерминированных хеша конверта `billium.accounting.fact.v1`

1. **`sourceFactRef` (ключ идентичности факта, не зависит от `cursorSeq`):**
   ```text
   sourceFactRef = "sha256:" + sha256_hex(JCS({
     "aggregateRef": aggregateRef,
     "environment": environment,
     "factType": factType,
     "installationRef": installationRef,
     "revision": revision,
     "sellerRef": sellerRef
   }))
   ```
2. **Транспортный `digest` (целостность конкретного конверта):**
   ```text
   digest = "sha256:" + sha256_hex(JCS(envelopeWithoutRootDigest))
   ```
3. **Экономический дайджест `economicContentSha256` (для 3-путевой сверки реплеев):**
   - В белый список проекции входят: 6 полей `sourceFactRef`-кортежа + `buyerPartyRef`, `billiumLegalDocId`, `contractRef`, `originalFactRef`, `economicDate`, `settlementChannel`, `revenueRecognitionPolicy`, `servicePeriod` (отсутствующие опциональные → `null`).
   - `money` нормализуется в `{ "currency": "RUB", "minorUnits": "14640000" }` (ISO 4217 целое строкой; `"146400.0"` и `"146400.00"` дают один дайджест; дробь меньше минорной единицы отклоняется).
   - `taxContext` включает `{ "priceIncludesVat", "taxabilityClass" }` (подсказка `vatRateCode` проверяется отдельно и при расхождении с `VatLotTracker` даёт `VAT_HINT_MISMATCH`).
   - Массивы `advancePaymentRefs` и `settledAdvanceRefs` (элементы `{docNo, docDate, settledGrossMinor, sourceFactRef}`) сортируются по UTF-16 представлению их JCS с сохранением кратности.
   - Исключены из проекции: `schema`, `specRevision`, `cursorSeq`, `occurredAt`, корневые `sourceFactRef` и `digest`.

---

## 3. Десять закрытых типов фактов `factType`

| № | `factType` | Класс субкниги | Требование на стороне `billium-rust` |
|---:|---|---|---|
| 1 | `payment.captured` | `cash_in` | Уникальный аутентичный фактический эффект провайдера, `settlementChannel` (`bank_wire` / `card_acquiring` / `sbp`), `occurredAt` строго `UTC Z`. |
| 2 | `refund.succeeded` | `cash_out` | Обязателен `originalFactRef` (канонический `sha256:` исходного платежа). |
| 3 | `invoice.issued` | `receivable` | Заполнять `billiumLegalDocId`, `revenueRecognitionPolicy` (`IMMEDIATE_ON_ISSUE` \| `UPFRONT_ACT_DEFERRED_98_01`), `servicePeriod` (для РБП `98.01`), `advancePaymentRefs` и `settledAdvanceRefs` (для строки `5б` СФ/УПД `5.03`). |
| 4 | `credit_note.issued` | `receivable` | Обязателен `originalFactRef` (исходный `invoice.issued`, чтобы `AiFina` взяла историческую ставку НДС, напр. `20%` для отгрузок 2025 г. vs `22%` для 2026+). |
| 5 | `write_off.recorded` | `receivable` | Безнадёжное списание ДЗ (в `AiFina` уходит на `63/91.02` + забаланс `007`, без вычета НДС). |
| 6 | `allocation.applied` | `noncash_allocation` | Некассовый зачёт аванса на обязательство; `originalFactRef` / ссылки на партии авансов. |
| 7 | `allocation.reversed` | `noncash_allocation` | Сторно ранее применённой аллокации. |
| 8 | `exposure.over_refund` | `exception` | Технический перевозврат шлюза (отделён от `cash_out`). |
| 9 | `exposure.over_capture` | `exception` | Излишнее списание шлюза (отделено от `cash_in`). |
| 10 | `exposure.discrepancy` | `exception` | Нераспределённая техническая разница шлюза. |

---

## 4. Протокол доставки и сверки счёта `62` (`Δ === 0`)

```mermaid
sequenceDiagram
    autonumber
    participant B as "billium-rust (FinBridge Export)"
    participant A as "aifina-bridges (Ingress + GL 62)"

    B->>A: "POST /api/v1/seams/finbridge/wakeup (Ed25519(JCS), cursorSeq)"
    A->>B: "GET /api/v1/aifina/facts?afterCursor=10400&limit=100"
    B-->>A: "Батч billium.accounting.fact.v1 (RFC 8785 JCS + Ed25519)"
    A->>B: "POST /api/v1/aifina/cursors/ack (ackedCursorSeq = 10450)"
    A->>B: "GET /api/v1/aifina/reconciliation/account-62?atCursorSeq=10450"
    B-->>A: "billium.reconciliation.subledger_balance.v1 {openReceivablesMinor, unappliedCashMinor, openExposuresMinor, currency, digest}"
```

На стороне `AiFina` проверяются два тождества в копейках (`Δ === 0`):
- `Delta_62_01 = Billium_Open_AR_minor - (GL_Saldo_Dt_62_01_minor - GL_Net_FX_Reval_RUB_62_01_minor) - Quarantine_AR_Delta_minor === 0`
- `Delta_62_02 = Billium_Unapplied_Cash_minor - GL_Saldo_Kt_62_02_minor - Quarantine_Cash_Delta_minor === 0`

Следовательно, `billium-rust` обязан уметь **детерминированно** вычислять агрегаты `openReceivablesMinor`, `unappliedCashMinor` и `openExposuresMinor` строго на любой зафиксированный водяной знак **`atCursorSeq`** в разрезе `(org/seller, currency)`!
