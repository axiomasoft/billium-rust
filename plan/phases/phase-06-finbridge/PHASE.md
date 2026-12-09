# Фаза 06. Поставка фактов AiFina

Подписанный экспорт и сверка на одном курсоре проходят согласованные эталоны производителя и потребителя.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P6.1](P6.1-accounting-facts.md) | [P2.4](../../phases/phase-02-ledger/P2.4-ledger-pilot.md), [P4.1](../../phases/phase-04-documents/P4.1-numbering.md), [P5.2](../../phases/phase-05-execution/P5.2-evidence-repair.md) | Проведённая команда атомарно записывает домен, receipt, outbox и проекцию. Повтор не меняет число фактов. |
| [P6.2](P6.2-cursor-export.md) | [P6.1](../../phases/phase-06-finbridge/P6.1-accounting-facts.md), [P1.3](../../phases/phase-01-platform/P1.3-outbox-feed.md) | После потери wakeup очередной pull и повторный ack доставляют неизменённые факты. Алиасы и нейтральные маршруты используют один service. |
| [P6.3](P6.3-balance-reconciliation.md) | [P6.2](../../phases/phase-06-finbridge/P6.2-cursor-export.md) | После следующего платежа запрос старого курсора даёт прежние три суммы и digest. Проверен начальный курсор 0. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 14–25 человеко-дней.
