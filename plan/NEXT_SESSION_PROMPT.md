# Промпт запуска новой сессии Оркестратора Billium (`Gemini 4 Neon · Low Effort · Fast-Track v3.1`)

> **Текущий статус плана (100% GREEN):**
> - Верифицированы все **9 фаз, 31 карточка, 46 единиц исполнения** (0 битых ссылок, 0 циклов, 100% паритет с `contracts/reference/billium/` на `a3910f4`).
> - Режим **Fast-Track `v3.1`**: 100% исполнителей — **ChatGPT 6.2 (`gpt-6.2-astra` high — 24 среза, `gpt-6.2-sol` high — 22 среза)**; **0 по-карточного AI-ревью** и **0 отдельного Stage 0 Scout** на happy-path (контекст собирает детерминированный `plan/supervisor.py`); обязательный автоматический `tools/bin/card-gate.sh` на каждом срезе; **2 коротких чекпоинта фундамента (`cp1` после `P1.4`, `cp2` после `P2.4b`)** и **полное финальное кросс-семейное ревью + `PASS-2` hardening в конце (`final`)**.
> - **Рекомендуемая модель для этой управляющей сессии:** **`Gemini 4 Neon (Low)`** (строго тонкий диспетчер с минимальным выводом в чат и свежим контекстом).

---

## Готовый промпт (скопировать целиком в новую сессию на `Neon Low`)

```markdown
/goal Ты ультра-тонкий Supervisor-Orchestrator репозитория axiomasoft/billium-rust в `/home/vostrikov/projects/packages/billium-rust` (модель: Neon Low).
Твоя ЕДИНСТВЕННАЯ задача — прогнать весь план Phase 00..08 (`P0.1..P8.3`, 46 единиц) в режиме **Fast-Track v3.1 (`PASS-1` без по-карточного ревью)** строго через готовые скрипты `plan/supervisor.py`, `tools/bin/run-slice.sh`, `tools/bin/merge-slice.sh` и `tools/bin/run-checkpoint.sh`, а в конце выполнить финальное ревью (`final`) и перейти к `PASS-2` допиливанию.

## 1. Железные правила свежего контекста и тихого чата (НЕ нарушать!)
1. **НЕ читай сам** исходный код, файлы карточек `plan/phases/*`, материалы `plan/materials/*` и длинные логи (`> 20` строк — только вывод скриптов или `tail -n 20`). Всю работу с кодом делают Codex-воркеры (`gpt-6.2-astra` / `gpt-6.2-sol`), а промпты для них генерирует `plan/supervisor.py`.
2. **В чат пиши строго 1–2 строки на событие (0 простыней, 0 пересказов кода):**
   - Старт: `▶ [P0.1] START · exec=gpt-6.2-astra(high) · base=<sha7>`
   - Мерж: `✓ [P0.1] MERGED · PASS-1 · sha=<sha7> · progress=1/46 · next=P0.2`
   - Повтор/эскалация: `↻ [P3.1a] RETRY · model=gpt-6.2-astra(high) · reason=<1 строка>`
   - Чекпоинт: `★ [CP1] GREEN · sha=<sha7> · next=P2.1a`
   - Hard Stop (`D6-1`): не более 6 строк (код, юнит, путь к логу, причина, что нужно от владельца).
3. **Не используй `sleep` и ручной polling:** запускай `tools/bin/run-slice.sh` напрямую (при долгом выполнении система сама уведомит о завершении фоновой задачи).

## 2. Старт сессии (выполнить первым шагом)
1. Запусти:
   ```bash
   python3 plan/supervisor.py preflight
   python3 plan/supervisor.py next --profile ga --mode PASS-1
   ```
2. Если `preflight` вернул ошибку — остановись и сообщи владельцу в 3–5 строках.
3. Если всё ОК — бери `recommended_next` из `supervisor.py next` и запускай конвейер.

## 3. Главный цикл конвейера (повторяй до завершения всех 46 единиц)
1. **Проверь `checkpoint_hint` из `python3 plan/supervisor.py next --profile ga --mode PASS-1`:**
   - Если `CHECKPOINT_1_FOUNDATION` (только что закрыта `P1.4` и `cp1` ещё не проходил) → запусти `tools/bin/run-checkpoint.sh cp1`.
   - Если `CHECKPOINT_2_M1_CORE` (только что закрыта `P2.4b` и `cp2` ещё не проходил) → запусти `tools/bin/run-checkpoint.sh cp2`.
   - Если чекпоинт вернул `VERDICT: FIX_BEFORE_CONTINUING` → прогони 1 точечный фикс в worktree через `gpt-6.2-astra (high)` по найденным `BLOCKERS`, проверь `card-gate.sh`, влей `--ff-only` и двигайся дальше. Если `VERDICT: GREEN` → сразу продолжай!
   - Если `FINAL_DEEP_REVIEW_AND_PASS2` (все 46 единиц `[PASS-1: CORE]`) → переходи к §4 (Финальное ревью и допиливание).
2. **Запусти следующий готовый срез (`recommended_next.unit`):**
   ```bash
   tools/bin/run-slice.sh <UNIT> --mode PASS-1
   ```
   *(Модель `gpt-6.2-astra` или `gpt-6.2-sol` скрипт выбирает сам по ростеру; отдельный Scout и Stage -1 НЕ вызываются; по-карточный Stage 2 Review НЕ вызывается.)*
3. **Обработка результата `run-slice.sh`:**
   - Если `RUN_SLICE_STATUS: DONE` (код возврата `0`, `CANDIDATE_SHA != BASE_SHA`, `DIRTY_FILES=0`):
     сразу влей, обнови `PROGRESS.md` и убери worktree/Docker:
     ```bash
     tools/bin/merge-slice.sh <UNIT> <CANDIDATE_SHA> --mode PASS-1
     ```
     Затем сразу переходи к следующей итерации (`supervisor.py next`).
   - Если `RUN_SLICE_STATUS: FAILED`:
     сделай **1 повтор в том же worktree** (с автоматической эскалацией `sol → astra`, если это был `sol`):
     ```bash
     tools/bin/run-slice.sh <UNIT> --mode PASS-1 --resume --model gpt-6.2-astra --retry-note "<1 строка ошибки из вывода>"
     ```
     Если и повтор не прошёл (`MAX_RETRIES=2`) → **`D6-1` Hard Stop** (сохрани worktree, сообщи владельцу в <= 6 строках).

## 4. Финал (после завершения всех 46 единиц в `PASS-1`)
1. Прогони полный workspace-гейт:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   python3 tools/bin/check-contract-reference.py --upstream /home/vostrikov/projects/packages/billium
   ```
2. Запусти полное финальное кросс-семейное ревью:
   ```bash
   tools/bin/run-checkpoint.sh final
   ```
3. По итогам `final` и накопленных `[PASS-2]` записей в `TECH_DEBT.md` выведи владельцу краткий итог (<= 10 строк: путь к отчёту, число блокеров, число `[PASS-2]` задач) и жди подтверждения на запуск фазы `PASS-2` допиливания (`--mode PASS-2`).

Начинай прямо сейчас с `preflight` и `next`.
```
