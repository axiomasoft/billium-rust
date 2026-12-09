# Фаза 01. PostgreSQL и протокол записи

Одна финансовая транзакция, один владелец записи, изолированное чтение и воспроизводимый feed.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P1.1](P1.1-tenant-storage.md) | [P0.4](../../phases/phase-00-foundation/P0.4-conformance-index.md) | Под billium_app в нестандартной схеме один продавец читает только свой срез через TenantTx. |
| [P1.2](P1.2-atomic-receipts.md) | [P1.1](../../phases/phase-01-platform/P1.1-tenant-storage.md) | Одинаковые key и digest возвращают сохранённое тело после перезапуска. Другой digest даёт исходный конфликт. |
| [P1.3](P1.3-outbox-feed.md) | [P1.2](../../phases/phase-01-platform/P1.2-atomic-receipts.md) | Читатель догоняет хвост без потери события между созданием snapshot и чтением. |
| [P1.4](P1.4-module-authority.md) | [P1.3](../../phases/phase-01-platform/P1.3-outbox-feed.md) | Все четыре композиции соблюдают M/O/X. Отключение модуля сохраняет lookup и историческое чтение. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 18–32 человеко-дней.
