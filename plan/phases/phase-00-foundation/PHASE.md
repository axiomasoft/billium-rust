# Фаза 00. Контракты, лёгкое ядро и инструменты

Воспроизводимая сборка минимального ядра, зафиксированные wire-байты и независимый эталон PHP/Dart.

| Карточка | После | Результат при приёмке |
|---|---|---|
| [P0.1](P0.1-workspace-gate.md) | Можно начинать | Из чистого checkout cargo metadata видит только объявленные пакеты. Собственный gate проходит на billium-ci. |
| [P0.2](P0.2-money-time.md) | [P0.1](../../phases/phase-00-foundation/P0.1-workspace-gate.md) | Один minor распределяется между тремя долями в стабильном порядке. Сумма частей и знак сохраняются при возврате. |
| [P0.3](P0.3-wire-codec.md) | [P0.2](../../phases/phase-00-foundation/P0.2-money-time.md) | Подпись проверяется публичным ключом по kid; при изменении байта проверка отказывает. |
| [P0.4](P0.4-conformance-index.md) | [P0.3](../../phases/phase-00-foundation/P0.3-wire-codec.md) | Один общий денежный вектор проходит на трёх runtime с исходным expected. |

## Phase GREEN

1. Все §6 этой фазы прошли независимую проверку. Каждый зарегистрированный пробел связан с тестом и владельцем. Выпуск профиля требует закрытого PASS-2 его функций.
2. В корне workspace выполнить один фазовый прогон.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 tools/bin/check-contract-reference.py
```

3. Проверить конечный результат фазы на текущем candidate, приложить SHA, digest и отчёт к [трекеру](../../../PROGRESS.md). Оценка с проверками и исправлениями 12–20 человеко-дней.
