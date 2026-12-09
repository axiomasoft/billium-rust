# Billium Rust (`axiomasoft/billium-rust`) — протокол исполнения карточек и промпт запуска оркестратора

> **Базовый контекст и приоритет (`Precedence Law`):** для всех фаз и карточек `billium-rust` действует [`00-ARCHITECTURE-BOUNDARY.md`](00-ARCHITECTURE-BOUNDARY.md) (Rust Billing Core + Thin Laravel Bridge `0%` логики + нулевая общая БД с `AiFina` + канонические конверты `billium.accounting.fact.v1` / `billium.reconciliation.subledger_balance.v1` / `payment.observation.v1` поверх `Ed25519(JCS)`). Все стандарты конвейера перенесены из боевой практики `AiFina 2.0` (`v2.2`–`v2.4` Smart Slicing + `v3.0` Two-Pass Mode `PASS-1 FAST_CORE` / `PASS-2 DEEP_HARDEN`).

---

## 1. Назначения и границы полномочий

| Роль | Модель | Результат |
|---|---|---|
| Супервизор (Оркестратор) | **`agy/gemini-4-neon-low`** *(ультра-тонкий диспетчер, минимальный вывод в чат, свежий контекст)* | Выбирает готовую ветвь DAG, сохраняет pin репозитория, делегирует код/ревью, не читает исходники/спеки/длинные логи в свой контекст, пишет в чат строго 1–3 строки статуса на этап, ведёт `PROGRESS.md` и запускает RCA при отказе R2. |
| Deep Card Detailing Architect | `codex/gpt-6.2-astra (high)` | Stage -1 (`billium-spec-refiner`), запись `## Slice Manifest`, Reuse Manifest, `§2..§6` (`§6-PASS1`/`§6-PASS2`) прямо в предстоящие карточки на pin родителей. |
| Context Scout | `agy/gemini-4-hydrogen-low` | Read-only бриф до Stage 1 (включая проверку `plan/materials/` и реальных путей/сигнатур на `HEAD`). |
| Executor (`Stage 1`) | **0 `Hydrogen` в Stage 1!** Только две сильные пары по профилю карточки: **Пара A (`codex/gpt-6.2-astra (high)`)** — схемы/DDL, формальные контракты, FinBridge JCS/Ed25519, OpenAPI, тонкий Laravel-мост; **Пара B (`agy/gemini-4-neon-high`)** — AR-леджер, usage/rating/schedule движки, execution/54-FZ SPI, PG 19 `TenantTx` + `FORCE RLS`, outbox/idempotency. | Чистая реализация в изолированном `git worktree` строго по `§2<x>` / `§6<x>` с зелёным `tools/bin/card-gate.sh`. **`Neon XHigh`** зарезервирован строго для **Round 3 Recovery** после RCA. |
| Primary Reviewer (`Stage 2`) | Всегда другое семейство относительно автора: для Пары A — **`agy/gemini-4-carbon-medium`**, для Пары B — **`codex/gpt-6.2-astra (medium)`** (`high` на критичных узлах). На Round 2 / дельта effort понижается до `low`. | Независимая read-only рецензия в `bwrap --ro-bind` без `.git` по `billium-pragmatic-reviewer`. |
| Второй подписант (Release Gate) | `codex/gpt-6.2-astra (xhigh)` + `agy/gemini-4-carbon-medium (:ro)` | Два независимых `APPROVED` на одинаковые `CANDIDATE_SHA` и `evidence_digest` на финальном GA/Release Gate и FinBridge Conformance Gate. |
| Phase GREEN Auditor | Свежая read-only сессия `codex/gpt-6.2-astra (medium/high)` | После последнего принятого узла фазы проверяет `PHASE.md`, полный фазовый `--workspace` гейт и метрики скорости. |

В `author_history` попадают семейства всех авторов изменений карточки, включая фиксы и продолжение прерванной попытки.

---

## 2. Матрица маршрутизации и зависимостей (`Phase 00 .. Phase 0N`)

| Task ID | Карточка | Срез / паттерн | Context Scout | Executor | Reviewer | Зависимости | Профиль |
|---|---|---|---|---|---|---|---|
| P0.1 | [P0.1 Workspace и первый проверяемый пакет](phases/phase-00-foundation/P0.1-workspace-gate.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | — | M1-Core |
| P0.2 | [P0.2 Деньги, доли, идентификаторы и даты](phases/phase-00-foundation/P0.2-money-time.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P0.1 | M1-Core |
| P0.3 | [P0.3 JCS, подпись, wire-деньги и ошибки](phases/phase-00-foundation/P0.3-wire-codec.md) | SLICE 2 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P0.2 | M1-Core |
| P0.4 | [P0.4 Эталон поведения и каталог переиспользования](phases/phase-00-foundation/P0.4-conformance-index.md) | SLICE 2 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P0.3 | M1-Core |
| P1.1 | [P1.1 Базовая схема и изоляция TenantTx](phases/phase-01-platform/P1.1-tenant-storage.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P0.4 | M1-Core |
| P1.2 | [P1.2 Финансовая сессия и устойчивые квитанции](phases/phase-01-platform/P1.2-atomic-receipts.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.1 | M1-Core |
| P1.3 | [P1.3 Доставка, inbox и протокол feed](phases/phase-01-platform/P1.3-outbox-feed.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.2 | M1-Core |
| P1.4 | [P1.4 Модули, конфигурация и полномочия](phases/phase-01-platform/P1.4-module-authority.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.3 | M1-Core |
| P2.1 | [P2.1 Обязательства, инвойсы и корректировки](phases/phase-02-ledger/P2.1-receivables.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.4 | M1-Core |
| P2.2 | [P2.2 Наблюдения платежей и восстановление очереди](phases/phase-02-ledger/P2.2-observations.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P2.1 | M1-Core |
| P2.3 | [P2.3 Аллокации, возврат доступного остатка и расхождения](phases/phase-02-ledger/P2.3-settlements.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P2.2 | M1-Core |
| P2.4 | [P2.4 Первый сквозной Laravel-клиент в ledger-only](phases/phase-02-ledger/P2.4-ledger-pilot.md) | SLICE 3 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P2.3 | M1-Core |
| P3.1 | [P3.1 Приём usage и воспроизводимые агрегаты](phases/phase-03-commercial/P3.1-usage.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.4 | GA |
| P3.2 | [P3.2 Стратегии цены, rating и замороженные основания](phases/phase-03-commercial/P3.2-pricing.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.4 | GA |
| P3.3 | [P3.3 Периоды, occurrence и выпуск долга](phases/phase-03-commercial/P3.3-schedule.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P3.2, P2.1 | GA |
| P3.4 | [P3.4 Связанные коррекции и оплата слотов](phases/phase-03-commercial/P3.4-commercial-corrections.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P3.1, P3.3, P2.3 | GA |
| P4.1 | [P4.1 Финализация, номер и исправление документа](phases/phase-04-documents/P4.1-numbering.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P2.3 | GA |
| P4.2 | [P4.2 Рендер, хранение и доставка](phases/phase-04-documents/P4.2-rendering.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P4.1 | GA |
| P5.1 | [P5.1 Адаптер исполнения и операции провайдера](phases/phase-05-execution/P5.1-execution-admission.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P1.4, P2.2 | GA |
| P5.2 | [P5.2 Callback custody и сверка провайдера](phases/phase-05-execution/P5.2-evidence-repair.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P5.1, P2.2 | GA |
| P5.3 | [P5.3 Фискальные intent, подтверждение и коррекция](phases/phase-05-execution/P5.3-fiscal.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P5.2, P4.1 | GA |
| P5.4 | [P5.4 Согласия, расписание взыскания и вмешательство](phases/phase-05-execution/P5.4-collection.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P5.1, P2.3 | GA |
| P6.1 | [P6.1 Десять фактов и три дайджеста](phases/phase-06-finbridge/P6.1-accounting-facts.md) | SLICE 2 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P2.3, P4.1, P5.2 | GA |
| P6.2 | [P6.2 Pull, ack, wakeup и автономный обмен](phases/phase-06-finbridge/P6.2-cursor-export.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P6.1, P1.3 | GA |
| P6.3 | [P6.3 Исторический баланс и договор с потребителем](phases/phase-06-finbridge/P6.3-balance-reconciliation.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P6.2 | GA |
| P7.1 | [P7.1 Полное OpenAPI и доступ к host-only операциям](phases/phase-07-delivery/P7.1-http-surface.md) | SLICE 2 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P2.4, P3.4, P4.2, P5.3, P5.4, P6.3 | GA |
| P7.2 | [P7.2 Установка PHP-пакета, драйверы и старые клиенты](phases/phase-07-delivery/P7.2-laravel-bridge.md) | SLICE 2 | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P7.1 | GA |
| P7.3 | [P7.3 Сборка профилей и эксплуатация](phases/phase-07-delivery/P7.3-operations.md) | SINGLE | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P7.1 | GA |
| P8.1 | [P8.1 Применение истории и проверка целостности](phases/phase-08-migration/P8.1-history-import.md) | SLICE 2 | agy/gemini-4-hydrogen-low | agy/gemini-4-neon-high | codex/gpt-6.2-astra (medium) | P3.4, P4.2, P5.3, P5.4, P6.3 | GA |
| P8.2 | [P8.2 Потребительские сценарии и межъязыковой паритет](phases/phase-08-migration/P8.2-parity-gate.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P7.2, P7.3, P8.1 | GA |
| P8.3 | [P8.3 Смена владельца и выпуск GA](phases/phase-08-migration/P8.3-authority-cutover.md) | SINGLE | agy/gemini-4-hydrogen-low | codex/gpt-6.2-astra (high) | agy/gemini-4-carbon-medium | P8.2 | GA |

---

## 3. Цикл одной карточки

### Stage -1. Детализация предстоящих карточек (`billium-spec-refiner`)
`codex/gpt-6.2-astra (high)` до старта Stage 0 читает `plan/00-ARCHITECTURE-BOUNDARY.md`, `plan/materials/`, `plan/specs/09-clean-hexagonal-and-shared-primitives.md`, `architecture/generated/ast-facts.json` и живые сигнатуры на `HEAD`. Записывает прямо в карточку:
- классификацию `SINGLE` vs `SLICE` + таблицу `## Slice Manifest` (при `SLICE`);
- **Mandatory Reuse Manifest** (точные `crate::Symbol` из `billium-core`/`billium-ports`/`billium-store-pg`/`billium-testkit` + «Do NOT Re-Implement»);
- 4-слойную раскладку `domain / ports / application / adapters` и PG 19 `FORCE RLS` дельту (`§2`);
- файловый план с лимитом `<= 450 LOC`/файл (hard cap `480 LOC`) и `--max-added-loc`;
- пронумерованный **`§6 Shared Verification Checklist`** (с разделением `§6-PASS1` / `§6-PASS2` в режиме `v3.0`) и точную команду `tools/bin/card-gate.sh` (`§5`).

### Stage 0. Опережающий бриф (`Context Scout`)
`agy/gemini-4-hydrogen-low` (read-only, таймаут `480s`) собирает pin `BASE_SHA`, hash карточки, реальные пути Modify/Create, сигнатуры `путь:строка`, ссылки на эталоны `plan/materials/` и точные команды гейта. После внедрения `billium-ctx` использует `billium-ctx verify-freshness|locate|slice`.

### Stage 1. Исполнение и быстрый барьер (`billium-rust-executor`)
- Изолированный `git worktree` от `BASE_SHA` (вне путей с ведущей точкой).
- Общий `CARGO_TARGET_DIR="$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target"` между worktree (с общим lock: shared для cargo, exclusive для очистки).
- **4 системных закона R1:**
  1. **Сквозная проводка через боевую точку входа:** тесты проходят через реальный `CommandBus` / `SemanticQuery` / `Axum` OpenAPI / `TenantTx` PG 19 (0 `InMemory` заглушек в production).
  2. **Точное совпадение с контрактами и стандартами:** `billium.accounting.fact.v1`, `billium.reconciliation.subledger_balance.v1`, `payment.observation.v1`, RFC 8785 JCS (440 векторов + `JCS-FINBRIDGE-SOURCE-FACT-REF-009`), RFC 9457 `ProblemDetails`, `Ed25519(JCS)`, `UTC Z`.
  3. **Жёсткие потолки и fail-closed:** `Money` `i64` minor units, `0` float, `0` GL-счетов, `0%` бизнес-логики в `bridges/billium-laravel`, Paired `FORCE RLS TO billium_app`.
  4. **Fast-Loop + 3-Minute Pre-Commit Self-Audit:** итерация через `cargo check -p <domain>` + `< 2s` `--lib` тесты; тяжёлые PG 19 / API сборки не чаще 2 раз за проход; проверка zero/empty-base, приоритета ошибок (`401/403 -> 409/423 -> 400/422`) и точных сохранённых копеечных/дайджестных утверждений.
- **Scoped Card Gate + Zero Mutation Testing:** на каждой карточке прогонять ТОЛЬКО `tools/bin/card-gate.sh -p <touched_crates> --max-added-loc <budget>` (plus PHPStan/PHPUnit ТОЛЬКО если затронут `bridges/billium-laravel`). Полный `--workspace` запускается 1 раз на `Phase GREEN`. Мутационные тесты запрещены.
- **Elastic `Locked Write Set`:** обоснованное расширение в пределах `/home/vostrikov/projects/billium-rust` (не затрагивающее `Forbidden`) фиксируется исполнителем в `WRITE_SET_EXPANSION` с 1-строчной причиной без остановки конвейера.
- **Таймауты и пульсовый watchdog:** `3600s` на слайс (`5400s` на крупные/релизные карточки); не прерывать пока активны процессы или растёт лог; рестарт только при 900s полного простоя с сохранением `worktree`.

### Stage 2. Независимое ревью (`billium-pragmatic-reviewer`)
- `git archive <CANDIDATE_SHA>` монтируется в `bwrap --ro-bind` без `.git` (корень определяется по маркеру `.agent-root`, `project_root_markers = [".git", ".agent-root"]`, `0` MCP в Stage 1/2).
- Прагматичный 80/20 порог: `APPROVED` при `0 BLOCKER` и `0 MAJOR` (все неконтрактные/теоретические хвосты → `NOTE` в `TECH_DEBT.md`).
- На `R2+` дельта-ревью effort рецензента понижается до `low`; запрещено добавлять новые не-регрессионные блокеры.
- **Speed & R2 Escalation Override + `2+1 Smart RCA Escalation`:**
  - `MAX_ROUNDS = 2` (цель `R1 APPROVED`), исключительный `R3 Recovery` строго после RCA.
  - **Без автопрыжка на `neon-xhigh` в R2:** даже при `>= 3 BLOCKER` на R1 выполнять R2 на `neon-high` (Пара B) или `gpt-6.2-astra (high)` (Пара A). `neon-xhigh` зарезервирован строго для R3 Recovery после RCA.
  - Если `R2` не прошёл → обязательный короткий read-only `RCA` (`SPEC_OR_PLAN_GAP` / `MODEL_CAPABILITY_OR_CONTEXT` / `ENV_OR_GATE_FLAKINESS`) с записью в `${BILLIUM_SUPERVISOR_STATE_DIR}/plan-retrospective-log.jsonl` → 1 финальный `R3 Recovery`. При `Blocker` в R3 → `D6-1` Hard Stop.

### Stage 3. Слияние, гигиена диска/Docker и ретро
- `git merge --ff-only` принятого `CANDIDATE_SHA` в `main`.
- Обязательная уборка после **каждого** мержа:
  - `git worktree remove --force` и удаление `ro-bundles/<TASK>-*`;
  - зачистка утекших `OnceLock` PG 19 контейнеров с мёртвым PID (`docker ps -a --format '{{.ID}} {{.Names}}' | grep -E ' billium-'`) + `docker volume prune -f`;
  - под exclusive lock прунинг артефактов старше `120 мин` в общем `CARGO_TARGET_DIR`.
- **Механическая пара запуска (`0` простоя):** на старте `SINGLE` карточки `P(N)` (или на старте финального слайса `P(N)b`/`c`) оркестратор в фоне запускает `Stage -1 Astra (high)` → `Stage 0 Scout` для `P(N+1)`.
- **Post-Card Retro Loop + `billium-primitives-curator`:** один раз после мержа финального слайса `P(N)` (или досрочный 1-минутный мини-ретро после `P(N)a`, если `a` ушёл в R2/RCA) запускается ретро-агент (`Neon Medium`) с записью 1–2 уроков в `$BILLIUM_SUPERVISOR_STATE_DIR/lessons-learned.md` + обновление каталога `plan/specs/09-clean-hexagonal-and-shared-primitives.md`.

---

## 4. Дисциплина свежего контекста Оркестратора (`Silent-Chat Protocol`)
1. **Нулевой балласт:** Оркестратор никогда не читает исходный код, полные спеки/материалы и логи `> 30` строк (только `tail -n 30` или пути файлов в `$BILLIUM_SUPERVISOR_STATE_DIR/logs/`).
2. **Контракт ответа субагентов (`<= 8` строк):** каждый субагент пишет полный отчёт в файл и возвращает `STATUS | CANDIDATE_SHA | GATE_EXIT | BLOCKERS | MAJORS | REPORT_PATH | NEXT`.
3. **Минимализм в чате (1–3 строки на событие):**
   - `▶ [P1.2a] START · exec=neon-high · rev=astra-med · base=<sha7>`
   - `✓ [P1.2a] DONE · R1 APPROVED · sha=<sha7> · next=P1.2b`
   - `↻ [P1.2a] R2→RCA(<CLASS>) · fix=<action> · R3=<model>`

---

## 5. Протокол умного слайсинга карточек (`Smart Slicing v2.4`)
1. Один файл карточки `P(N)` на диске, 1..3 атомарных слайса (`a`, `b`[, `c`]) с таблицей `## Slice Manifest` и секциями `§2a/§2b[/§2c]`, `§5a/§5b[/§5c]`, `§6a/§6b[/§6c]`:
   - **Pattern 1 (Horizontal):** `a` = Domain + Ports + PG 19 DDL + pure unit/proptest (`< 5s`, `0` Docker); `b` = PG 19 `TenantTx`/`FORCE RLS` adapters + `CommandBus`/`SemanticQuery` prod wiring + Axum/OpenAPI routes + restart/concurrency E2E.
   - **Pattern 2 (Vertical):** 1–2 независимые вертикальные подсистемы end-to-end на слайс.
   - **Pattern 3 (Rust Core + Thin Bridge):** `a` = Rust Billing Core + OpenAPI 3.1 / `Ed25519(JCS)` контракт; `b` = Thin Laravel Bridge (`bridges/billium-laravel` — 0% бизнес-логики).
2. **Zero-Stub Slice Boundary Law:** слайсу `a` запрещено ставить `todo!()`/`InMemory`-заглушки в production-конструкторы ради `b`; ревьюеру `a` запрещено ставить `BLOCKER`/`MAJOR` за пункты `§6b`/`DEFERRED_TO_SLICE(b)`.

---

## 6. Two-Pass Execution Mode (`v3.0` — `PASS-1 FAST_CORE` vs `PASS-2 DEEP_HARDEN`)
1. **`PROGRESS.md` статус:** каждая карточка/слайс несёт бейдж `[PASS-1: CORE]` или `[PASS-2: HARDENED]`.
2. **`PASS-1` (`FAST_CORE`):** цель `15–25 мин`, `MAX_ROUNDS = 1` (`R1`). Реальная компилируемая L0-совместимая минимальная рабочая версия по `§6-PASS1`: реальные типы, порты, PG 19 DDL + `FORCE RLS`, happy-path, боевой wiring, `< 5s` `--lib`/unit smoke tests (`0` заглушек, `0` float, `0` GL-счетов, `0%` логики в Laravel). Все глубокие edge-cases и Docker/PG 19 матрицы уходят в `NOTE [PASS-2]` → `TECH_DEBT.md` с тегом `[PASS-2]`.
3. **`PASS-2` (`DEEP_HARDEN`):** последовательно после `PASS-1` или параллельно на второй машине в ветке `refactor/audit-*` (с отдельным `CARGO_TARGET_DIR="$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target-audit"`). Закрывает все `[PASS-2]` записи в `TECH_DEBT.md`, полные PG 19 restart/RLS/concurrency матрицы, FinBridge 440+ JCS golden vectors и переводит карточку в `[PASS-2: HARDENED]`.

---

## 7. Скиллы и CLI-вызовы воркеров
- Явно указывать скилл в промпте и требовать `Skill invoked: <name>` в первой строке:
  - Stage -1: `billium-spec-refiner`
  - Stage 1: `billium-rust-executor`
  - Stage 2: `billium-pragmatic-reviewer`
  - Post-merge: `billium-primitives-curator`

```bash
# Stage 0, read-only scout
agy --model gemini-4-hydrogen-low --effort low --mode plan --sandbox \
  --print-timeout 480s --output-format text --print "$SCOUT_PROMPT"

# Stage 1 (Пара A: Astra High / Пара B: Neon High; 0 Hydrogen)
codex -a never exec --ephemeral -s workspace-write \
  -m gpt-6.2-astra -c 'model_reasoning_effort="high"' "$EXEC_PROMPT"
# или:
agy --model gemini-4-neon-high --effort high --mode accept-edits --sandbox \
  --print-timeout 3600s --output-format stream-json --print "$EXEC_PROMPT"

# Stage 2, :ro bwrap без .git (на Round 2 effort=low)
codex -a never exec --ephemeral --skip-git-repo-check -s read-only \
  -m gpt-6.2-astra -c "model_reasoning_effort=\"$REVIEW_EFFORT\"" "$REVIEW_PROMPT"
# или (для Пары A):
agy --model gemini-4-carbon-medium --effort "$REVIEW_EFFORT" --mode plan --sandbox \
  --print-timeout 1800s --output-format text --print "$REVIEW_PROMPT"
```

---

## 8. Шаблон запуска новой сессии Оркестратора (`Gemini 4 Neon Low`)

```text
/goal Ты ультра-тонкий Supervisor-Orchestrator репозитория axiomasoft/billium-rust (запущен на Neon Low).
Твоя ЕДИНСТВЕННАЯ задача — вести конвейер карточек Phase 00..0N по plan/EXECUTION-ROSTER-AND-ORCHESTRATOR-PROMPT.md (§1–§7) в режиме EXECUTION_MODE=PASS-1 (или PASS-2 по указанию владельца) и сохранять контекст свежим.

ЖЕЛЕЗНЫЕ ПРАВИЛА:
1. САМ НЕ читай исходники, полные спеки/материалы и длинные логи (>30 строк — только tail -n 30 или путь в $BILLIUM_SUPERVISOR_STATE_DIR/logs/).
2. В чат пиши строго 1–3 строки статуса на старт/финиш карточки/слайса, RCA или Hard Stop.
3. От каждого субагента требуй подробный лог на диск и ответ <= 8 строк (STATUS, SHA, GATE_EXIT, BLOCKERS, MAJORS, REPORT_PATH, NEXT).
4. Явно вызывай скиллы .agents/skills/billium-{spec-refiner,rust-executor,pragmatic-reviewer,primitives-curator}, соблюдай Smart Slicing v2.4 (## Slice Manifest), Two-Pass v3.0, Scoped Card Gate (0 mutation tests, 0 --workspace на карточке), общую CARGO_TARGET_DIR и Post-Merge Disk & Docker Hygiene.
```
