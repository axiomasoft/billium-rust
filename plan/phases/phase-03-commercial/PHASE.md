# Фаза 03. Usage, rating и schedule

От принятого факта до обязательства и корректировки с воспроизводимыми условиями и неизменной историей.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P3.1](P3.1-usage.md) | [P1.4](../../phases/phase-01-platform/P1.4-module-authority.md) | Один snapshot воспроизводится из member-набора с тем же digest. |
| [P3.2](P3.2-pricing.md) | [P1.4](../../phases/phase-01-platform/P1.4-module-authority.md) | Один run воспроизводит строки и налоговый снимок по исходным revision и периоду. |
| [P3.3](P3.3-schedule.md) | [P3.2](../../phases/phase-03-commercial/P3.2-pricing.md), [P2.1](../../phases/phase-02-ledger/P2.1-receivables.md) | Два ensure на один период возвращают одну экономическую операцию. Для нулевого результата сохраняется occurrence.no_charge.v1. |
| [P3.4](P3.4-commercial-corrections.md) | [P3.1](../../phases/phase-03-commercial/P3.1-usage.md), [P3.3](../../phases/phase-03-commercial/P3.3-schedule.md), [P2.3](../../phases/phase-02-ledger/P2.3-settlements.md) | База и overage создают отдельные требования к надлежащим плательщикам. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 24–42 человеко-дней.
