# Billium Rust (`axiomasoft/billium-rust`) — протокол Fast-Track исполнения (`v3.1`) и ростер

> **Базовый контекст (`Precedence Law`):** для всех фаз и карточек действует [`00-ARCHITECTURE-BOUNDARY.md`](00-ARCHITECTURE-BOUNDARY.md) (Rust Billing Core + Thin Laravel Bridge `0%` логики + нулевая общая БД с `AiFina` + канонические конверты `billium.accounting.fact.v1` / `billium.reconciliation.subledger_balance.v1` / `payment.observation.v1` поверх `Ed25519(JCS)`).
> **Почему Fast-Track `v3.1`:** исходная доменная модель PHP Billium (`a3910f4`, 153 таблицы, 34 миграции) и L0-примитивы `aifina-core` уже лежат рядом на диске. Поэтому мы убираем тяжёлую бюрократию на каждой из 46 единиц (нет `Stage -1` на карточку, нет отдельного `Stage 0` Scout на happy-path, нет по-карточного `Stage 2` AI-ревью), оставляем **жёсткий автоматический `card-gate.sh` на каждом срезе**, **2 коротких чекпоинта фундамента (`cp1`/`cp2`)** и **полное финальное кросс-семейное ревью + `PASS-2` hardening в самом конце**.

---

## 1. Назначения и границы полномочий

| Роль | Модель / Инструмент | Задача и границы |
|---|---|---|
| **Наблюдатель / Оркестратор** | **`agy/gemini-4-neon-low`** *(ультра-тонкий диспетчер, Silent-Chat)* | Не читает исходники, спеки и длинные логи. Работает строго через 4 скрипта: `plan/supervisor.py preflight\|next`, `tools/bin/run-slice.sh`, `tools/bin/merge-slice.sh`, `tools/bin/run-checkpoint.sh`. В чат пишет 1–3 строки на событие. |
| **Детерминированный сборщик контекста** | **`plan/supervisor.py exec-prompt`** *(0 LLM-токенов, < 0.2s)* | Заменяет `Stage -1` и `Stage 0 Scout` на happy-path: автоматически вшивает `BASE_SHA`, `card_sha256`, пути доноров (`packages/billium @ a3910f4`, `aifina`), живой список файлов workspace, L0-законы и `§1–§6` карточки. *(Опциональный `scout-prompt` используется только при аварийном восстановлении.)* |
| **Исполнители (`Stage 1`, 100% ChatGPT 6.2)** | **`codex/gpt-6.2-astra (high)`** *(24 среза — фундамент, RLS, AR-леджер, Execution/Custody, FinBridge JCS/62, Importer)*<br>**`codex/gpt-6.2-sol (high)`** *(22 среза — Outbox/Feed, Usage/Rating/Schedule, Documents, 54-ФЗ, Collection, OpenAPI, Laravel Bridge, Ops/Cutover)* | Работают в изолированном `git worktree` от `BASE_SHA` с общим `CARGO_TARGET_DIR`, напрямую читают донорские репо (read-only), портируют/дорабатывают код, доводят до `EXIT 0` `tools/bin/card-gate.sh` и делают 1 чистый коммит. В `PASS-1` паркуют тяжёлые `§6-PASS2` матрицы в `TECH_DEBT.md` с тегом `[PASS-2]`. |
| **Автоматический барьер (на каждом срезе)** | **`tools/bin/card-gate.sh`** *(создаётся в `P0.1`)* | `cargo fmt --check`, `cargo clippy -p <touched> --all-targets -- -D warnings`, `billium-ci` L0-линты (0 float, 0 GL, 0 `sqlx::Any`, 0 `chrono`/`serde_jcs`, 0 `billium_rust`), потолок `<= 480 LOC`/файл и `--max-added-loc`, `check-contract-reference.py`, scoped тесты, условный PHPStan/PHPUnit при касании `bridges/billium-laravel/`. |
| **Чекпоинты фундамента (`cp1`, `cp2`) и Финальное ревью (`final`)** | **`agy/gemini-4-carbon-medium`** *(read-only, другое семейство относительно Codex)* | **НЕ запускается на отдельных карточках!** Только 2 коротких аудита фундамента (5–10 мин после `P1.4` и `P2.4b`, чтобы не плодить кривую базу на 20+ карточек) + полное финальное ревью и план `PASS-2` hardening после `P8.3`. |

---

## 2. Матрица маршрутизации и зависимостей (`Phase 00 .. Phase 08` — 31 карточка, 46 единиц)

| Task ID | Карточка | Срез / паттерн | Context | Executor (`ChatGPT 6.2`) | Review Gate | Зависимости | Профиль |
|---|---|---|---|---|---|---|---|
| P0.1 | [P0.1 Workspace и первый проверяемый пакет](phases/phase-00-foundation/P0.1-workspace-gate.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | — | M1-Core |
| P0.2 | [P0.2 Деньги, доли, идентификаторы и даты](phases/phase-00-foundation/P0.2-money-time.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | P0.1 | M1-Core |
| P0.3 | [P0.3 JCS, подпись, wire-деньги и ошибки](phases/phase-00-foundation/P0.3-wire-codec.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | P0.2 | M1-Core |
| P0.4 | [P0.4 Эталон поведения и каталог переиспользования](phases/phase-00-foundation/P0.4-conformance-index.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | P0.3 | M1-Core |
| P1.1 | [P1.1 Базовая схема и изоляция TenantTx](phases/phase-01-platform/P1.1-tenant-storage.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | P0.4 | M1-Core |
| P1.2 | [P1.2 Финансовая сессия и устойчивые квитанции](phases/phase-01-platform/P1.2-atomic-receipts.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp1` | P1.1 | M1-Core |
| P1.3 | [P1.3 Доставка, inbox и протокол feed](phases/phase-01-platform/P1.3-outbox-feed.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `cp1` | P1.2 | M1-Core |
| P1.4 | [P1.4 Модули, конфигурация и полномочия](phases/phase-01-platform/P1.4-module-authority.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | **`CHECKPOINT 1 (cp1)`** | P1.3 | M1-Core |
| P2.1 | [P2.1 Обязательства, инвойсы и корректировки](phases/phase-02-ledger/P2.1-receivables.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp2` | P1.4 | M1-Core |
| P2.2 | [P2.2 Наблюдения платежей и восстановление очереди](phases/phase-02-ledger/P2.2-observations.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp2` | P2.1 | M1-Core |
| P2.3 | [P2.3 Аллокации, возврат доступного остатка и расхождения](phases/phase-02-ledger/P2.3-settlements.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `cp2` | P2.2 | M1-Core |
| P2.4 | [P2.4 Первый сквозной Laravel-клиент в ledger-only](phases/phase-02-ledger/P2.4-ledger-pilot.md) | SLICE 2 (P3) | `supervisor.py` | `a: astra (high)` / `b: sol (high)` | **`CHECKPOINT 2 (cp2)`** | P2.3 | M1-Core |
| P3.1 | [P3.1 Приём usage и воспроизводимые агрегаты](phases/phase-03-commercial/P3.1-usage.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P1.4 | GA |
| P3.2 | [P3.2 Стратегии цены, rating и замороженные основания](phases/phase-03-commercial/P3.2-pricing.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P1.4 | GA |
| P3.3 | [P3.3 Периоды, occurrence и выпуск долга](phases/phase-03-commercial/P3.3-schedule.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P3.2, P2.1 | GA |
| P3.4 | [P3.4 Связанные коррекции и оплата слотов](phases/phase-03-commercial/P3.4-commercial-corrections.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P3.1, P3.3, P2.3 | GA |
| P4.1 | [P4.1 Финализация, номер и исправление документа](phases/phase-04-documents/P4.1-numbering.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P2.3 | GA |
| P4.2 | [P4.2 Рендер, хранение и доставка](phases/phase-04-documents/P4.2-rendering.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P4.1 | GA |
| P5.1 | [P5.1 Адаптер исполнения и операции провайдера](phases/phase-05-execution/P5.1-execution-admission.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P1.4, P2.2 | GA |
| P5.2 | [P5.2 Callback custody и сверка провайдера](phases/phase-05-execution/P5.2-evidence-repair.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P5.1, P2.2 | GA |
| P5.3 | [P5.3 Фискальные intent, подтверждение и коррекция](phases/phase-05-execution/P5.3-fiscal.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P5.2, P4.1 | GA |
| P5.4 | [P5.4 Согласия, расписание взыскания и вмешательство](phases/phase-05-execution/P5.4-collection.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P5.1, P2.3 | GA |
| P6.1 | [P6.1 Десять фактов и три дайджеста](phases/phase-06-finbridge/P6.1-accounting-facts.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P2.4, P4.1, P5.2 | GA |
| P6.2 | [P6.2 Pull, ack, wakeup и автономный обмен](phases/phase-06-finbridge/P6.2-cursor-export.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P6.1, P1.3 | GA |
| P6.3 | [P6.3 Исторический баланс и договор с потребителем](phases/phase-06-finbridge/P6.3-balance-reconciliation.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P6.2 | GA |
| P7.1 | [P7.1 Полное OpenAPI и доступ к host-only операциям](phases/phase-07-delivery/P7.1-http-surface.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P2.4, P3.4, P4.2, P5.3, P5.4, P6.3 | GA |
| P7.2 | [P7.2 Установка PHP-пакета, драйверы и старые клиенты](phases/phase-07-delivery/P7.2-laravel-bridge.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P7.1 | GA |
| P7.3 | [P7.3 Сборка профилей и эксплуатация](phases/phase-07-delivery/P7.3-operations.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P7.1 | GA |
| P8.1 | [P8.1 Применение истории и проверка целостности](phases/phase-08-migration/P8.1-history-import.md) | SLICE 2 | `supervisor.py` | `codex/gpt-6.2-astra (high)` | `card-gate` → `final` | P3.4, P4.2, P5.3, P5.4, P6.3 | GA |
| P8.2 | [P8.2 Потребительские сценарии и межъязыковой паритет](phases/phase-08-migration/P8.2-parity-gate.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | `card-gate` → `final` | P7.2, P7.3, P8.1 | GA |
| P8.3 | [P8.3 Смена владельца и выпуск GA](phases/phase-08-migration/P8.3-authority-cutover.md) | SINGLE | `supervisor.py` | `codex/gpt-6.2-sol (high)` | **`FINAL DEEP REVIEW + PASS-2`** | P8.2 | GA |

---

## 3. Цикл одной единицы исполнения (`Fast-Track v3.1`)

Все вызовы обёрнуты в скрипты репозитория — оркестратор (`Neon Low`) никогда не собирает длинные bash-команды вручную и не читает код.

### Шаг 1. Выбор следующей единицы
```bash
python3 plan/supervisor.py next --profile ga --mode PASS-1
```
Возвращает компактный JSON: `recommended_next` (с моделью `gpt-6.2-astra` или `gpt-6.2-sol`), `progress` и `checkpoint_hint` (`CHECKPOINT_1_FOUNDATION`, `CHECKPOINT_2_M1_CORE` или `FINAL_DEEP_REVIEW_AND_PASS2`).

### Шаг 2. Запуск исполнителя в изолированном worktree
```bash
tools/bin/run-slice.sh <UNIT> --mode PASS-1
```
Скрипт автоматически:
1. Создаёт `git worktree` в `$BILLIUM_SUPERVISOR_STATE_DIR/worktrees/<UNIT>` от текущего `HEAD` `main` с общим `CARGO_TARGET_DIR="$BILLIUM_SUPERVISOR_STATE_DIR/cargo-target"`.
2. Генерирует закреплённый промпт через `plan/supervisor.py exec-prompt <UNIT>` (с `BASE_SHA`, `card_sha256`, живым деревом файлов и путями доноров `packages/billium` и `aifina`).
3. Запускает `codex -a never exec --ephemeral -s workspace-write -C "$WT_DIR" --add-dir "$REPO_DIR/.git" --add-dir "$CARGO_TARGET_DIR" -m "$MODEL" -c 'model_reasoning_effort="high"'` (таймаут `3600s`).
4. Возвращает оркестратору **строго <= 15 строк** (`RUN_SLICE_STATUS`, `CANDIDATE_SHA`, `EXIT`, `RECEIPT`).

### Шаг 3. Восстановление при сбое (`MAX_RETRIES = 2`, без потери worktree)
Если `run-slice.sh` вернул `STATUS: FAILED` (ненулевой exit, незакоммиченные файлы или падение gate):
1. **Попытка 2 (Resume в том же worktree):**
   - Для `gpt-6.2-sol`: сначала 1 повтор на `sol`, либо сразу эскалация на `gpt-6.2-astra`:
     ```bash
     tools/bin/run-slice.sh <UNIT> --mode PASS-1 --resume --model gpt-6.2-astra --retry-note "<1 строка из tail лога>"
     ```
   - Для `gpt-6.2-astra`: 1 повтор с `--resume --retry-note "<1 строка из tail лога>"`.
2. Если и после попытки 2 срез не прошёл → **`D6-1` Hard Stop** (сохранить `worktree`, выдать владельцу <= 6 строк с путём к логу и причиной).

### Шаг 4. Слияние и гигиена диска/Docker
При `RUN_SLICE_STATUS: DONE` (gate зелёный, коммит есть, дерево чистое) **без по-карточного AI-ревью** сразу выполняем:
```bash
tools/bin/merge-slice.sh <UNIT> <CANDIDATE_SHA> --mode PASS-1
```
Скрипт атомарно:
1. Делает `git merge --ff-only <CANDIDATE_SHA>` в `main`.
2. Обновляет `PROGRESS.md` (`[DONE] | [PASS-1: CORE] | <sha12>`) и коммитит `chore(progress)`.
3. Удаляет временный `worktree` и ветку `slice/<UNIT>`.
4. Чистит утекшие `billium-*` PG-контейнеры + `docker volume prune -f` и прунит старые (>120 мин) артефакты `CARGO_TARGET_DIR` под эксклюзивным `flock`.

### Шаг 5. Чекпоинты (`cp1`, `cp2`) и Финальное ревью (`final`)
- После `P1.4` → `tools/bin/run-checkpoint.sh cp1` (5–10 мин read-only аудит фундамента на `gemini-4-carbon-medium`). Если `VERDICT: FIX_BEFORE_CONTINUING` — запустить 1 короткий фикс на `gpt-6.2-astra (high)` до продолжения в Phase 02.
- После `P2.4b` → `tools/bin/run-checkpoint.sh cp2` (5–10 мин read-only аудит M1-Core + `bridges/billium-laravel`).
- После `P8.3` (весь код написан!) → `tools/bin/run-checkpoint.sh final` (глубокое кросс-семейное ревью всего репозитория + закрытие `[PASS-2]` в `TECH_DEBT.md` и полный `--workspace` прогон).

---

## 4. Дисциплина свежего контекста Оркестратора (`Silent-Chat Protocol`)

1. **Нулевой балласт:** Оркестратор (`Gemini 4 Neon Low`) **никогда** не читает исходный код, карточки плана целиком и длинные логи (`> 20` строк — только через `tail -n 20` или вывод скриптов `supervisor.py`/`run-slice.sh`/`merge-slice.sh`).
2. **Минимализм в чате пользователя (1–3 строки на событие):**
   - `▶ [P0.1] START · exec=gpt-6.2-astra(high) · base=<sha7>`
   - `✓ [P0.1] MERGED · PASS-1 · sha=<sha7> · progress=1/46 · next=P0.2`
   - `↻ [P3.1a] RETRY · escalate=gpt-6.2-astra(high) · reason=<1 line>`
   - `★ [CP1] GREEN · foundation verified · resuming Phase 02`
   - `⛔ [D6-1] STOP · unit=<UNIT> · log=<path> · reason=<1 line>`
3. **Уведомления фоновых команд:** не делать busy-poll и не вызывать `sleep`; запускать `run-slice.sh` с ожиданием завершения/уведомления и сразу двигаться к следующей единице.
4. **Промпт запуска новой сессии:** см. [`plan/NEXT_SESSION_PROMPT.md`](NEXT_SESSION_PROMPT.md).
