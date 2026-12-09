# Фаза 08. Перенос истории, пилот и выпуск

Повторяемый перенос и учение по смене владельца с нулевой необъяснённой дельтой и подписанным актом сверки.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P8.1](P8.1-history-import.md) | [P3.4](../../phases/phase-03-commercial/P3.4-commercial-corrections.md), [P4.2](../../phases/phase-04-documents/P4.2-rendering.md), [P5.3](../../phases/phase-05-execution/P5.3-fiscal.md), [P5.4](../../phases/phase-05-execution/P5.4-collection.md), [P6.3](../../phases/phase-06-finbridge/P6.3-balance-reconciliation.md) | Сверка на одном барьере даёт те же counts, minor и digest по seller/currency, следующий номер и доступный watermark. |
| [P8.2](P8.2-parity-gate.md) | [P7.2](../../phases/phase-07-delivery/P7.2-laravel-bridge.md), [P7.3](../../phases/phase-07-delivery/P7.3-operations.md), [P8.1](../../phases/phase-08-migration/P8.1-history-import.md) | Отчёт указывает SHA источника/кандидата, сценарий, expected/actual и digest. Итоги разделены по клиентам и версиям. |
| [P8.3](P8.3-authority-cutover.md) | [P8.2](../../phases/phase-08-migration/P8.2-parity-gate.md) | На репетиции новый writer принимает следующую команду после закрытия старого, старый ключ возвращает исходную квитанцию. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 18–34 человеко-дней.
