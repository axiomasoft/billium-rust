| Срез | Источник и сценарий | Ожидаемые значения PHP | Проверка Rust |
|---|---|---|---|
| P3.4a | Billium `a3910f4`, `CorrectionIntegrationSmokeTest::test_late_usage_reprices_full_original_period` | За октябрь 2026 года 100 единиц дают 10000 USD minor, поздние 50 по второй ступени дают отдельное требование на 4000, всего 14000. Исходный период и требование сохраняются. | `cargo test -p billium-store-pg --test usage_correction_smoke` проверяет эти суммы, цепочку баз и единственную публикацию при повторе с другим ключом. |
