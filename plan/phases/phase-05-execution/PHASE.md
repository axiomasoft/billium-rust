# Фаза 05. Платежи, фискализация и взыскание

Провайдерские эффекты, возвраты, чеки и разрешения взыскания восстанавливаются после сбоя.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P5.1](P5.1-execution-admission.md) | [P1.4](../../phases/phase-01-platform/P1.4-module-authority.md), [P2.2](../../phases/phase-02-ledger/P2.2-observations.md) | Частичный capture с последующим refund ограничен подтверждённой ёмкостью и повторим по исходной квитанции. |
| [P5.2](P5.2-evidence-repair.md) | [P5.1](../../phases/phase-05-execution/P5.1-execution-admission.md), [P2.2](../../phases/phase-02-ledger/P2.2-observations.md) | Подтверждённое отсутствие позволяет только разрешённый следующий переход. Неполная проверка оставляет исход unknown. |
| [P5.3](P5.3-fiscal.md) | [P5.2](../../phases/phase-05-execution/P5.2-evidence-repair.md), [P4.1](../../phases/phase-04-documents/P4.1-numbering.md) | Авторизация без cash effect не выпускает чек. Capture и refund связываются со своими фискальными intent. |
| [P5.4](P5.4-collection.md) | [P5.1](../../phases/phase-05-execution/P5.1-execution-admission.md), [P2.3](../../phases/phase-02-ledger/P2.3-settlements.md) | Один шаг с просрочкой вызывает одно действие и фиксирует его результат. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 27–48 человеко-дней.
