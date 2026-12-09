# Ход переноса Billium

Контрактный снимок проверен отдельно (`python3 tools/bin/check-contract-reference.py`). Статус карточки меняется после приёмки. В поле прохода указывают `[PASS-1: CORE]` или `[PASS-2: HARDENED]`.

| Единица работы | Карточка | Профиль | Статус | Проход | Candidate / evidence |
|---|---|---|---|---|---|
| P0.1 | [P0.1 Workspace и первый проверяемый пакет](plan/phases/phase-00-foundation/P0.1-workspace-gate.md) | M1-Core | [DONE] | [PASS-1: CORE] | `09c975140dd1` |
| P0.2 | [P0.2 Деньги, доли, идентификаторы и даты](plan/phases/phase-00-foundation/P0.2-money-time.md) | M1-Core | [DONE] | [PASS-1: CORE] | `048a20a5c313` |
| P0.3a | [P0.3 JCS, подпись, wire-деньги и ошибки](plan/phases/phase-00-foundation/P0.3-wire-codec.md) | M1-Core | [DONE] | [PASS-1: CORE] | `5b56aac56695` |
| P0.3b | [P0.3 JCS, подпись, wire-деньги и ошибки](plan/phases/phase-00-foundation/P0.3-wire-codec.md) | M1-Core | [DONE] | [PASS-1: CORE] | `e867d9ee3ea2` |
| P0.4a | [P0.4 Эталон поведения и каталог переиспользования](plan/phases/phase-00-foundation/P0.4-conformance-index.md) | M1-Core | [DONE] | [PASS-1: CORE] | `d6571e8c40e7` |
| P0.4b | [P0.4 Эталон поведения и каталог переиспользования](plan/phases/phase-00-foundation/P0.4-conformance-index.md) | M1-Core | [DONE] | [PASS-1: CORE] | `2979ff79e664` |
| P1.1 | [P1.1 Базовая схема и изоляция TenantTx](plan/phases/phase-01-platform/P1.1-tenant-storage.md) | M1-Core | [DONE] | [PASS-1: CORE] | `6a7faea60922` |
| P1.2 | [P1.2 Финансовая сессия и устойчивые квитанции](plan/phases/phase-01-platform/P1.2-atomic-receipts.md) | M1-Core | [DONE] | [PASS-1: CORE] | `5e3f211c33a1` |
| P1.3a | [P1.3 Доставка, inbox и протокол feed](plan/phases/phase-01-platform/P1.3-outbox-feed.md) | M1-Core | [DONE] | [PASS-1: CORE] | `03f5c30cbfb1` |
| P1.3b | [P1.3 Доставка, inbox и протокол feed](plan/phases/phase-01-platform/P1.3-outbox-feed.md) | M1-Core | [DONE] | [PASS-1: CORE] | `d76bed5734ff` |
| P1.4 | [P1.4 Модули, конфигурация и полномочия](plan/phases/phase-01-platform/P1.4-module-authority.md) | M1-Core | [DONE] | [PASS-1: CORE] | `7c04a128bea5` |
| P2.1a | [P2.1 Обязательства, инвойсы и корректировки](plan/phases/phase-02-ledger/P2.1-receivables.md) | M1-Core | [DONE] | [PASS-1: CORE] | `3094b4911eec` |
| P2.1b | [P2.1 Обязательства, инвойсы и корректировки](plan/phases/phase-02-ledger/P2.1-receivables.md) | M1-Core | [DONE] | [PASS-1: CORE] | `4c3185492835` |
| P2.2 | [P2.2 Наблюдения платежей и восстановление очереди](plan/phases/phase-02-ledger/P2.2-observations.md) | M1-Core | [DONE] | [PASS-1: CORE] | `71d1c2526b1b` |
| P2.3 | [P2.3 Аллокации, возврат доступного остатка и расхождения](plan/phases/phase-02-ledger/P2.3-settlements.md) | M1-Core | [DONE] | [PASS-1: CORE] | `9e1ddd962887` |
| P2.4a | [P2.4 Первый сквозной Laravel-клиент в ledger-only](plan/phases/phase-02-ledger/P2.4-ledger-pilot.md) | M1-Core | [DONE] | [PASS-1: CORE] | `fb0c8822c0d6` |
| P2.4b | [P2.4 Первый сквозной Laravel-клиент в ledger-only](plan/phases/phase-02-ledger/P2.4-ledger-pilot.md) | M1-Core | [DONE] | [PASS-1: CORE] | `582762631872` |
| P3.1a | [P3.1 Приём usage и воспроизводимые агрегаты](plan/phases/phase-03-commercial/P3.1-usage.md) | GA | [DONE] | [PASS-1: CORE] | `fced39b57756` |
| P3.1b | [P3.1 Приём usage и воспроизводимые агрегаты](plan/phases/phase-03-commercial/P3.1-usage.md) | GA | [DONE] | [PASS-1: CORE] | `1ab15ad698a1` |
| P3.2a | [P3.2 Стратегии цены, rating и замороженные основания](plan/phases/phase-03-commercial/P3.2-pricing.md) | GA | [DONE] | [PASS-1: CORE] | `3e5fe45b9294` |
| P3.2b | [P3.2 Стратегии цены, rating и замороженные основания](plan/phases/phase-03-commercial/P3.2-pricing.md) | GA | [DONE] | [PASS-1: CORE] | `e2f6e41d102e` |
| P3.3 | [P3.3 Периоды, occurrence и выпуск долга](plan/phases/phase-03-commercial/P3.3-schedule.md) | GA | [DONE] | [PASS-1: CORE] | `2f25e063b0a3` |
| P3.4a | [P3.4 Связанные коррекции и оплата слотов](plan/phases/phase-03-commercial/P3.4-commercial-corrections.md) | GA | [DONE] | [PASS-1: CORE] | `3e5e4a722f94` |
| P3.4b | [P3.4 Связанные коррекции и оплата слотов](plan/phases/phase-03-commercial/P3.4-commercial-corrections.md) | GA | [DONE] | [PASS-1: CORE] | `ff7842d97823` |
| P4.1 | [P4.1 Финализация, номер и исправление документа](plan/phases/phase-04-documents/P4.1-numbering.md) | GA | [DONE] | [PASS-1: CORE] | `7185fc15fcd9` |
| P4.2 | [P4.2 Рендер, хранение и доставка](plan/phases/phase-04-documents/P4.2-rendering.md) | GA | [DONE] | [PASS-1: CORE] | `5e3f1123befd` |
| P5.1a | [P5.1 Адаптер исполнения и операции провайдера](plan/phases/phase-05-execution/P5.1-execution-admission.md) | GA | [DONE] | [PASS-1: CORE] | `6ece02cad22c` |
| P5.1b | [P5.1 Адаптер исполнения и операции провайдера](plan/phases/phase-05-execution/P5.1-execution-admission.md) | GA | [DONE] | [PASS-1: CORE] | `8a1eb2e6a4a5` |
| P5.2a | [P5.2 Callback custody и сверка провайдера](plan/phases/phase-05-execution/P5.2-evidence-repair.md) | GA | [DONE] | [PASS-1: CORE] | `45870df1360d` |
| P5.2b | [P5.2 Callback custody и сверка провайдера](plan/phases/phase-05-execution/P5.2-evidence-repair.md) | GA | [DONE] | [PASS-1: CORE] | `e8233b32466f` |
| P5.3 | [P5.3 Фискальные intent, подтверждение и коррекция](plan/phases/phase-05-execution/P5.3-fiscal.md) | GA | [DONE] | [PASS-1: CORE] | `fad51fa7c3eb` |
| P5.4a | [P5.4 Согласия, расписание взыскания и вмешательство](plan/phases/phase-05-execution/P5.4-collection.md) | GA | [DONE] | [PASS-1: CORE] | `e44cf9491696` |
| P5.4b | [P5.4 Согласия, расписание взыскания и вмешательство](plan/phases/phase-05-execution/P5.4-collection.md) | GA | [DONE] | [PASS-1: CORE] | `c45b19492094` |
| P6.1a | [P6.1 Десять фактов и три дайджеста](plan/phases/phase-06-finbridge/P6.1-accounting-facts.md) | GA | [DONE] | [PASS-1: CORE] | `887d00e7380f` |
| P6.1b | [P6.1 Десять фактов и три дайджеста](plan/phases/phase-06-finbridge/P6.1-accounting-facts.md) | GA | [DONE] | [PASS-1: CORE] | `1aa9afdebe60` |
| P6.2 | [P6.2 Pull, ack, wakeup и автономный обмен](plan/phases/phase-06-finbridge/P6.2-cursor-export.md) | GA | [DONE] | [PASS-1: CORE] | `ddb578a7f406` |
| P6.3 | [P6.3 Исторический баланс и договор с потребителем](plan/phases/phase-06-finbridge/P6.3-balance-reconciliation.md) | GA | [DONE] | [PASS-1: CORE] | `d2b9441abb5b` |
| P7.1a | [P7.1 Полное OpenAPI и доступ к host-only операциям](plan/phases/phase-07-delivery/P7.1-http-surface.md) | GA | [DONE] | [PASS-1: CORE] | `6abd948eeea3` |
| P7.1b | [P7.1 Полное OpenAPI и доступ к host-only операциям](plan/phases/phase-07-delivery/P7.1-http-surface.md) | GA | [DONE] | [PASS-1: CORE] | `d8b4d716eb1b` |
| P7.2a | [P7.2 Установка PHP-пакета, драйверы и старые клиенты](plan/phases/phase-07-delivery/P7.2-laravel-bridge.md) | GA | [DONE] | [PASS-1: CORE] | `3b81f19970b2` |
| P7.2b | [P7.2 Установка PHP-пакета, драйверы и старые клиенты](plan/phases/phase-07-delivery/P7.2-laravel-bridge.md) | GA | [DONE] | [PASS-1: CORE] | `420732bdc9fe` |
| P7.3 | [P7.3 Сборка профилей и эксплуатация](plan/phases/phase-07-delivery/P7.3-operations.md) | GA | [DONE] | [PASS-1: CORE] | `000fac576766` |
| P8.1a | [P8.1 Применение истории и проверка целостности](plan/phases/phase-08-migration/P8.1-history-import.md) | GA | [DONE] | [PASS-1: CORE] | `f8510209630d` |
| P8.1b | [P8.1 Применение истории и проверка целостности](plan/phases/phase-08-migration/P8.1-history-import.md) | GA | [DONE] | [PASS-1: CORE] | `af8d80c78320` |
| P8.2 | [P8.2 Потребительские сценарии и межъязыковой паритет](plan/phases/phase-08-migration/P8.2-parity-gate.md) | GA | [DONE] | [PASS-1: CORE] | `59664050e692` |
| P8.3 | [P8.3 Смена владельца и выпуск GA](plan/phases/phase-08-migration/P8.3-authority-cutover.md) | GA | [DONE] | [PASS-1: CORE] | `2dce5fe887a3` |
