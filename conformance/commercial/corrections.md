| Срез | Источник и сценарий | Ожидаемые значения PHP | Проверка Rust |
|---|---|---|---|
| P3.4a | Billium `a3910f4`, `CorrectionIntegrationSmokeTest::test_late_usage_reprices_full_original_period` | За октябрь 2026 года 100 единиц дают 10000 USD minor, поздние 50 по второй ступени дают отдельное требование на 4000, всего 14000. Исходный период и требование сохраняются. | `cargo test -p billium-store-pg --test usage_correction_smoke` проверяет эти суммы, цепочку баз и единственную публикацию при повторе с другим ключом. |
| P3.4b | AiFina `8df2346`, access spec §4.2 (partner pays base, customer pays add-on), and Billium `a3910f4`, `TokenOverageAcceptanceTest::test_token_overage_end_to_end_60_50_minus_10_kopeks` (initial booking), plus Dart BC-ENV-47 | A 300-token net overage at 2.00 RUB per 1000 tokens yields 60 kopecks for the customer. An input base price of 120.00 RUB yields 12000 kopecks for the sponsor for the same October period. | `conformance/commercial/sponsored_slot_smoke.sh /path/to/billium [dart]` exercises production `PgSchedule` on PG 19, verified both obligations, rollback on second-leg validation, replay, and Dart BC-ENV-47. The PG smoke ran in 1.24 s after fixture startup (7.93 s including cold container startup). |

### Schedule parity with Billium a3910f4

| Donor scenario | Observable behavior | Rust coverage or boundary |
|---|---|---|
| Schedule / HardeningOccurrenceServiceTest | Pause parks the cursor. Resume uses the configured calendar and materializes an already due period once. | Calendar gap, fold and contiguous period boundaries are exercised in `calendar.rs`. Effective-date pause and resume belong to the donor scheduler. |
| Schedule / OccurrenceCharacterizationTest | Revising planned work can supersede the planned incarnation. Pausing an obligated period preserves it and records an amendment. | `schedule_smoke.rs` checks revision CAS and the immutable booked occurrence through the typed root. |
| Schedule / OccurrenceExclusionTest | A proration carries its parent occurrence and remains subject to time-coverage exclusion. | The Rust tests check changed-calendar overlap and pinned elapsed-time and local-day fractions. |
| Rating / RatingPipelineDigestTest | Exact zero quantity requires an explicit reason. A nonzero quantity rounded to zero does not authorize a zero tariff. | The typed root distinguishes approved zero price and approved zero quantity. The schedule PG test replays the original no-charge receipt. |
| Contracts / CommercialWire and Schedule / OccurrenceIdentityTest | The donor negotiates the ensure envelope revision and refuses a wire interval inconsistent with its pinned period. | The Rust PG entry point accepts typed `EnsureOccurrence` with a schedule revision and ordinal. Legacy ensure.v1/v2 transport negotiation remains a donor check. |

### Correction parity with Billium a3910f4

| Donor scenario in CorrectionIntegrationSmokeTest | Rust result in usage_correction_smoke |
|---|---|
| `test_second_tax_only_policy_change_advances_same_usage_frontier` applies a new tax-policy revision at unchanged usage and books a second delta of 500 minor. | The typed correction input rejects a supplied tax replacement. Repricing under a new price publication preserves the original zero tax and original price. |
| `test_full_reversal_after_positive_correction_credits_the_entire_effective_basis` credits 26000 minor across original and supplemental invoices in one operation. | With 10000 and 4000 minor open on separate invoices, a credit of 12000 yields an `AllocationExceedsOpen` receipt under both release modes. Both balances and correction history are preserved. A subsequent credit of 4000 succeeds and replays twice. |
