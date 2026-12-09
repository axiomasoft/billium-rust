# Фаза 07. HTTP, Laravel и эксплуатация

У каждого поддерживаемого клиента есть производственный путь, у каждого включённого обработчика есть наблюдаемая работа и восстановление.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P7.1](P7.1-http-surface.md) | [P2.4](../../phases/phase-02-ledger/P2.4-ledger-pilot.md), [P3.4](../../phases/phase-03-commercial/P3.4-commercial-corrections.md), [P4.2](../../phases/phase-04-documents/P4.2-rendering.md), [P5.3](../../phases/phase-05-execution/P5.3-fiscal.md), [P5.4](../../phases/phase-05-execution/P5.4-collection.md), [P6.3](../../phases/phase-06-finbridge/P6.3-balance-reconciliation.md) | Для каждого используемого host-only вызова указан вызываемый endpoint/CLI с результатом и областью полномочий. Для readRender есть тест прежнего клиента. |
| [P7.2](P7.2-laravel-bridge.md) | [P7.1](../../phases/phase-07-delivery/P7.1-http-surface.md) | Замена активного провайдера и рендера в config не требует изменений ядра, а запрос старой операции сохраняет свой driver revision. |
| [P7.3](P7.3-operations.md) | [P7.1](../../phases/phase-07-delivery/P7.1-http-surface.md) | Минимальная сборка исключает providers и optional workers; remote запускает только выбранные компоненты и отражает состояние в ready. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 13–23 человеко-дней.
