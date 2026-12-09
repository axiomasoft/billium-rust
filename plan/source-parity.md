# От источника к принимаемому результату

Проверенная основная ветка PHP Billium — `a3910f4`. AiFina изучена по рабочему дереву на `e7a9319` (в нём есть локальные изменения документации), новый репозиторий до плана — `19c94de`. Для этого плана исходными данными служат DDL, публичные сигнатуры, код и тесты. Подготовленные ранее материалы сохраняют историю архитектурных решений. [Реестр PHP на зафиксированном SHA](https://github.com/axiomasoft/billium/blob/a3910f4407d253e0277cb75ee8fb3abe20a08654/specs/modules.json)

## Что переносится по блокам

Колонка «таблицы» считает уникальные `ownedTables`, «миграции» — `migrationIdentities`, «API/SPI» — символы опубликованного `resources/contracts/php-api.json` модуля, включая DTO. Эти символы требуют решения о совместимости, но не отдельного HTTP endpoint для каждого. Все имена таблиц, события, команды, версии, configKeys и порты доступны в [локальной копии реестра](../contracts/reference/billium/specs/modules.json).

| Источник в packages/core/modules | Таблицы | Миграции | API/SPI | Целевой владелец, что сохранять | Карточки |
|---|---:|---:|---:|---|---|
| platform | 32 | 7 | 116 | billium-platform. Сессии, routes/epoch, журнал commit, receipts и opaque lookup, bootstrap leases, inbox, outbox, import staging и lifecycle | P1.1–1.4, P8.1 |
| ledger | 21 | 5 | 44 | billium-ledger. Обязательства, invoice/lines, credit, settlement, распределения, исторические ревизии, owner proof, парковка и сверка возврата | P2.1–2.3 |
| usage | 13 | 2 | 36 | billium-usage. Исходные факты, полнота, политики, состав и доказательства воспроизводимости агрегата | P3.1 |
| rating | 13 | 2 | 64 | billium-rating. PriceVersion, tiers, commitments, snapshots, frozen basis, booking и коррекции | P3.2, P3.4 |
| schedule | 11 | 3 | 33 | billium-schedule. Компоненты, quote, периоды, revisions, occurrence, amendments и correction head | P3.3–3.4 |
| documents | 11 | 6 | 75 | billium-documents. Журнал номеров, issuer и legal ID, финализация, рендер, доставка, credit-note lines | P4.1–4.2 |
| execution | 35 | 4 | 132 | billium-execution. Merchant/credentials, capacity, платежи, авторизации, callback evidence, исходы, сверка и fiscal intent/evidence/projection | P5.1–5.3 |
| collection | 17 | 5 | 72 | billium-collection. Consent, разрешения, no-effect, tombstone, роли владельцев, policy migration, кейсы, сигналы, ручные вмешательства | P5.4 |
| **Итого** | **153** | **34** | **572** | Один логический владелец каждой исходной таблицы. Адаптеры и SQL собираются в billium-store-pg | P8.1 проверяет все 153 |

За пределами этих восьми каталогов `packages/core/src` содержит 117 исходных PHP-файлов (допуск, runner, конфигурация), `packages/contracts/src` — 87 (codec и wire), `packages/server/src` — 39, `packages/testkit/src` — 38. У четырёх верхнеуровневых PHP-пакетов ещё 233 записи о символах. У Dart-пакета 19 исходных файлов в `lib/`. Сохраняем его SDK и существующий межъязыковой тест как потребителя. OpenAPI описывает 24 установленных route и 31 код ошибки. Три ревизии спецификации — 0.1.0/2026-10, 0.2.0/2026-12 и текущая 0.3.0/2027-01. Идентификатор ревизии не является датой внедрения.

## Практическое повторное использование

| Решение | Какой код или данные взять | Что потребуется изменить | Доказательство |
|---|---|---|---|
| Взять байты и использовать как эталон | Закрытые схемы по `$id`, справочники, OpenAPI, revision locks, historical fixtures, PHP/Dart conformance adapters | Подключить Rust как нового участника существующего JSONL-протокола и загрузить транзитивные refs локально | Один вход, один независимый expected, три runtime. Никогда не «исправлять» expected по выдаче Rust |
| Извлечь SQL | Raw SQL внутри 34 PHP-миграций, `database/maintenance/validate-closing-documents.sql`, ограничения, индексы, функции, порядок блокировок | Сохранить историю версий и checksum исходных потоков. В собственном потоке SQL проверить schema qualification, владельца SECURITY DEFINER, search_path, grants, RLS и замену внутренних bigint PK на prefixed ULID | Сравнить каталоги PG, `EXPLAIN (ANALYZE, BUFFERS)` на обезличенной копии, планы чтения, изоляцию и результаты гонок |
| Перенести поведение | Прикладные фасады, reducers, admission и workers. Например, `Ledger::issueInvoice`, `ObservationApplier`, `MetricReducerRegistry`, `PricingStrategyRegistry`, `FiscalDriver` | Разобрать по доменным командам. Временная PG-процедура может обеспечить прежнюю атомарность, пока соответствующее правило переезжает в Rust. Закрепить один исполняемый экземпляр правила, оставить в БД ограничения целостности | Один и тот же журнал команд выполняется в изолированных PHP и Rust установках с одинаковыми часами и данными |
| Сохранить хостовые активы | Действующие provider SDK, renderer, хранилище, consent/notifier, PHP/Dart клиенты, форматы импорта/экспорта | Тонкий адаптер с проверяемым протоколом. PHP-код внутри общей SQL-транзакции преобразовать в одну Rust-команду или transactional participant в Rust | Golden + minimal-host, таймаут после внешнего эффекта, два конкурирующих запроса |
| Написать новую часть | Нативная проекция FinBridge, курсорная выдача с ack и срез баланса, binding хоста к командам Rust | Взять категории фактов из `AccountingFactMapper`, сохранять канонический envelope атомарно; подключить подписанный consumer | P6.1–6.3, P8.2, E2E-21 и F14 |

## Последние правки как отдельные требования

| Исходное свидетельство в Git PHP | Что проверить в новом пакете |
|---|---|
| `cd3b8d6`, `d665a5b`, `a8c825e` | Произвольная допустимая схема вместо привязки к public. В legacy включение RLS вызывает хост. В Rust установка включает обязательные парные политики до состояния ready, запросы проходят через TenantTx. |
| `3297564`, `348c339`, `4de0b6d` | Создание, пакетный backfill и финализация opaque receipt lookup. Проверить index lookup под RLS и короткое владение блокировкой. Именно эта таблица объясняет переход 152 → 153. |
| `d2139b7` | Команда валидации ограничений документов доступна внутри поставки и проходит на обновлённой пользовательской схеме. |
| `6937a7f`, `049f936`, `9c2fd98` | Время жизни операции у провайдера, lease процесса и сохранённый retry deadline различаются. Повтор после сбоя использует данные БД. |
| `2b7e3ab`, `9cb1089`, `5d2796d` | Исторические compatibility matrices, проверка sourceFactRef в codec, реальные календарные даты, метаданные 5б и код ставки в новой ревизии. |
| `a3910f4`, `specs/server/openapi.v1.json` | В старой инвентаризации 30 ProblemCode и 31 миграция. Текущие каталоги содержат **31** код и **34** миграции. Сохранить в том числе 401 billium.auth.unauthenticated и отличить его от 403. |

## Реестр приёмки

В P0.4 построить из закреплённого upstream записи `source SHA + тип + идентификатор → владелец → действие → путь Rust/SQL/host → сценарий PHP → ожидаемый эффект → результат Rust → evidence SHA`. Для одного публичного типа перечислять методы и варианты, включая не опубликованные через HTTP. Для PHP-специфичной точки DI фиксировать заменяющую привязку и пример вызывающего кода. Выбрать одно действие для каждого элемента: сохранён как есть, адаптирован, переехал в конкретный порт/хост, заменён версионированным контрактом. Отсутствие известного вызова у пилота оставляет элемент открытым на GA.

| Интерфейс приёмки | Полнота и источник | Пример строки |
|---|---|---|
| Нормативные требования | 185 записей `specs/requirements.json`, 121 правило текущей ревизии, 959 записей `specs/identities.json`. Обрабатывать также классификацию «вне границ» и исторические symbols. Нормативное правило без runtime-вектора получает структурную проверку из `fixtures/coverage.json`. | BC-ENV-45 → P3.1 → token с ненулевой дробной частью отклонён, целое значение воспроизводимо |
| Публичные вызовы | Снять `packages/*/resources/contracts/php-api.json`, восемь модульных manifests и соответствующие тесты. Проверить реальные вызовы через контейнер, события, консоль и jobs в приложении владельца | `Ledger::issueInvoice` → P2.1/P7.1 → одна атомарная команда. Чтение readRender → P4.2/P7.1 |
| HTTP | Сравнить method/path/name всех 24 записей, conditional registration по manifest, shape запроса, статус успешного ответа, problem и заголовки. Новые маршруты вести в отдельной версии/добавочной поверхности | `POST …/observations` → P2.2/P2.4 → 202 на parked, тот же receipt после повтора |
| Хранение | По строке на каждую из 153 таблиц и 34 migration IDs. Инвентаризировать колонки, PK/FK, uniques, checks, triggers, процедуры, grants, sequence, scope и retention из pg_catalog конкретной установки | `billium_opaque_receipt_lookup` → P1.2 → receipt восстанавливается после backfill и перезапуска. Для `billium_document_number_journal` сверяются series/issuer/next number |
| Клиенты и эксплуатация | `conformance/{clients,consumers,compatibility,import}`, `docs/operations/`, реальные host profiles и provider qualification. Старый PHP остаётся источником expected в отдельном изолированном контуре | Dart повторно принимает v1, корректно договаривается о v2. Backup restore не выдаёт второй writer |
| Эффекты которых нет в 24 маршрутах | Пройти по всем SPI, Artisan commands, hooks транзакции, расписаниям, jobs и хостовым расширениям, включая пользовательские config/DDL | Расчёт цены в прежнем host plugin → versioned Rust PricingStrategy, тот же исторический booking |

| Срез / источник | Исполняемое соответствие |
|---|---|
| P1.3a · PHP `a3910f4`, миграция platform 100002, `OutboxRelay`, `CommandPersistence`, `CustodyProcessorTest` | `PgInbox` возвращает исходную квитанцию при повторе, хранит исходные JCS-байты и отдельный экземпляр каждого конфликтующего digest. `PgRelay` арендует обе полосы с проверкой токена и поколения. Scoped PG 19 smoke `relay_and_inbox_preserve_custody_after_lost_ack` подтверждает один commit эффекта, сохранность байтов, обе доставки и продвижение seller watermark при сохранении команды. Измерение начинается после запуска PG 19. |
| P1.3b · PHP `a3910f4`, `EventFeedReader`, `FeedPruneBootstrapTest::test_pruned_old_cursor_requires_bootstrap_and_retains_the_complete_tail`, `FilteredFeedCompatibilityTest::test_unselected_empty_pages_advance_over_every_scanned_physical_row` | `PgFeed` закрепляет digest выборки, читает снимок и верхнюю границу в одном TenantTx REPEATABLE READ и удерживает хвост до bootstrap_ack. Smoke `scoped_bootstrap_hands_off_to_the_complete_filtered_tail` подтверждает повтор open/bootstrap, изоляцию продавца, сохранение хвоста при prune и продвижение через две пустые страницы. |
| P1.4 · PHP `a3910f4`, `ModuleCompositionTest`, `ModuleLifecycle`, `AuthorityCutoverTest` (MGATE-01, CT-20), миграция 100004 | Фиксированный manifest даёт M/O/X всех четырёх профилей и раздельную проверку read/write. Нативные миграции Rust проверяет SQLx. PG 19 smoke через `CommandBus`/`SemanticQuery` проверяет запрет нового допуска в draining, доступность исторической квитанции и привязку возврата к исходному владельцу после смены epoch. Таймер стартует после готовности PG 19. |
| P2.4b · PHP `a3910f4`, `HTTP-21`, `BC-ENV-21` (`payment/observation/apply-gap-parked-then-drained`, первая доставка), `PreparedCommand` | Laravel-хост через DI отправляет исходный канонический конверт и проверяет подписанные ответы standalone Rust-сервера на PG 19. Smoke сверяет квитанцию `observation:embedded-commerz:op-1#1` и подтверждённые суммы RUB `100.00`, `100.00`, `10.00`, `0.00`. |
| P3.1a · PHP `a3910f4`, `UsageAdmissionTest`, `ACC-CON-12`, `usage-source-conflict`, `usage/fact/valid-additive`, `usage/contracts/fact` | Через `PgUsage` на PG 19 повтор под ключом source/factId/revision возвращает исходную v2-квитанцию или legacy `duplicate`. Изменённое тело даёт конфликт, а исходные байты, точное количество, одна квитанция и одна публикация сохраняются. Smoke также проверяет чтение evidence по записанному контракту finality. Замер начинается после установки фикстуры. |
| P3.1b · PHP `a3910f4`, `usage/aggregation/{additive,distinct,gauge,completeness,replay-permutation}`, `commercial-modules/acceptance-replay/1` | `PgUsage` замораживает квалифицированное окно и воспроизводит исходный digest по сохранённым ревизиям. В PG 19 smoke сохранён точный вклад `12.000000001` из `usage.fact.v2`, а повтор freeze сохраняет одну публикацию. Проверки gauge повторяют ожидаемые результаты 4, 6 и 9. Формат новых снимков использует source/factId/revision из живого ingress и JCS для объединения opaque member refs. |
| P3.2a · PHP `a3910f4`, `PricingStrategyTest`, `rating/strategies/tier-boundaries` | `PgPricing` публикует неизменяемые версии через CommandBus и рассчитывает их через SemanticQuery. Smoke на PG 19 сверяет на количестве 100 результаты graduated 100 USD и volume 80 USD. Чистые сценарии проверяют fixed, дробную ставку per_unit, точность конверсии per_unit@2 и границы commitment по замороженному остатку. |
| P3.2b · PHP `a3910f4`, `RatingPipelineSnapshotTest`, `ProrationCalculatorTest`, `rating/tax/residual-corrections` | `PgPricing` фиксирует run по occurrence и повторяет расчёт через SemanticQuery по замороженным цене, периоду, usage frontier и tax snapshot. PG 19 smoke сверяет fixed без usage (10000/2000/12000 minor USD), metered revision 1 (1200/240/1440) и повтор после публикации цены v2. Unit проверяет 1500 minor USD за 15 из 31 дня и распределение налога 1/1/0. |
| P4.1 · PHP `a3910f4`, `DocumentsCharacterizationTest::test_legal_document_issue_numbering_receipt_display_metadata_and_void`, `DatabaseDocumentsNumberingParticipant`, migrations 600001–600006 | `PgDocuments` freezes approved lines and profile versions and issues through the financial command bus. PG 19 smoke checks `INV-2026-000001` through `000003` across two concurrent issuers and a rollback, matches the RUB 10000/2000/12000 minor-unit snapshot, and verifies the credit note's original document link and decimal-string legacy ID. |
| P3.3 · PHP `a3910f4`, `CommercialAnnualBookingTest`, `CommercialModuleCompositionTest`, `schedule/occurrences/business-identity`, `schedule/periods/calendar-cases` | `PgSchedule` фиксирует календарь и rated basis в корневой транзакции. Smoke сверяет годовой долг 14400 minor USD, повтор под другим ключом после новой ревизии и нулевой approved tariff с `occurrence.no_charge.v1` без долга. |
| P4.2 · PHP `a3910f4`, `DocumentRenderTest::test_render_request_idempotent_storage_timeout_retry_and_no_second_legal_document`, `test_read_render_auth_ttl_expiry_query_and_disabled_renderer_history_read`, and migration 600003 | `PgDocumentRendering` persists scoped render requests and attaches the byte digest after host storage succeeds. PG 19 smoke checks equivalent request replay without another render or upload, seller and tenant read isolation, and one queued attempt with one relay destination. The embedded signed HTTP profile exposes `readRender`. Timeout, expiry and delivery callback matrices are tracked in `TECH_DEBT.md`. |
| P5.3 · PHP `a3910f4`, `FiscalLifecycleTest`, `CaptureVoidCapacityTest`, `ActualEffectExtractor`, migration 700004 | PG 19 smoke `fiscal_smoke` exercises the production command bus and scoped query. An authorization for RUB 100 minor creates no intent. Capture and refund of RUB 50 minor each retain the original root, distinct receipt kinds, external IDs and one registration per intent. |
| P5.4b · PHP `a3910f4`, `CollectionInterventionTest::test_notification_outbox_dedupes_by_key_rejects_secrets_and_transport_ack_is_not_payment_success`, `CollectionWork`, migrations 800002/800004/800005 | `PgDunning` runs one overdue reminder with a stable message ID. PG 19 smoke verifies one delivery, one persisted ACK and customer-action signal, duplicate command replay and unchanged RUB 5000 minor debt. |

У Rust в этом срезе используется нативный курсор Ed25519(JCS) и неизменённый байтовый payload существующего `OutboxEvent`. Перенос старых HMAC-курсоров и полных PHP envelope относится к совместимости внешнего API. На текущей полосе outbox закреплены `events-2026-10-v1` и `billium.event.v1`. Прикладной хост подключает модульные читатели через `FeedSnapshotSource`. Подтверждение относится к bootstrap lease. Долговременные пины обязательных подписок, acknowledgeCursor и closeFeed относятся к отдельному жизненному циклу подписки.

PHP собирает публичный envelope из реестра контрактов. На базе P1.2 Rust хранит уже определённые `OutboxEvent` и JCS payload. `EventPublisher` получает эти байты и метаданные для подписи на границе хоста. Watermark Rust ограничен tenant, installation, seller и environment в `TenantTx`.

## Порты и расширения

В `specs/modules.json` 24 зарегистрированных порта. 23 предоставляет хост, `PaymentObservationSink` предоставляет execution. Это только реестр модульного допуска. Например, FiscalDriver, UsageAttribution и реестр pricing strategies обнаруживаются в публичных PHP-контрактах дополнительно.

| Модуль | Обязательные host-порты | Опциональные host-порты |
|---|---|---|
| platform | `FinancialAuthorityEvidence` | `EventPublisher` |
| ledger | `AuthContext`, `SellerContext`, `AuthorizationVerdict`, `FinancialSessionAdmission` | — |
| usage | — | — |
| rating | — | — |
| schedule | — | — |
| documents | `DocumentRenderer` | `DocumentStorage`, `DocumentDelivery`, `TaxSnapshotPort` |
| execution | `PaymentDrivers`, `WriterAdmission`, `DispatchEgress`, `MerchantCredentials`, `ProviderAbsenceVerifier`, `ExecutionOriginResolver`, `AdapterQualification`, `ExecutionReadiness` | `CallbackPayloadArchive`, `OriginalReplayAuthority`, `OriginalIdentityArchive` |
| collection | `CollectionConsentGuard` | `CollectionNotificationPort` |

Внешнее наблюдение в ledger-only использует подписанный ingress с разрешённым source/partition. В поставке со встроенным исполнителем PaymentObservationSink доставляет ту же модель через outbox/inbox. Настраивать доступность по квалификации конкретной установки.

## Сценарии потребителей в приёмочных данных P8.2

Собрать по одному сквозному примеру из каждой используемой группы `REQ-PROF-11..19` с указанием владельца данных и исходного сценария. Для SaaS и PHP-хоста проверить выдачу права самим хостом после подтверждения оплаченного периода. Для сети заведений — стабильность subscription/entitlement refs при переносе денежных данных. Для программы наград и продукта с внутренними единицами — сохранение их локальных журналов и исходных идентификаторов. В импорте `reference-recurring` и `reference-credits` отсутствующая историческая цена означает missing evidence; запрещено создавать платёж из текущей цены или превращать внутренние баллы в деньги. Для платных мест/ИИ показать раздельные customer charge и provider cost. Для сервиса сообщений — usage по активным пользователям за месяц и количеству сообщений. Для розничного потребителя — внешний адаптер заказов в remote-billium. Новые специфичные сценарии включать по подтверждённому требованию владельца.

В `conformance/integration-readiness.json` исходного проекта есть внешний evidence contract и явное условие `php_sole_writer` для legacy. Сохраняем этот oracle при чтении исторического результата. При cutover новый протокол проверяет того, кто действительно владеет записью по epoch. Успех локального теста не подменяет согласование смены финансовых полномочий.

| Источник | Проверка экспорта |
|---|---|
| P6.2 · AiFina `e7a9319` P9.1, S03.02 §2, JCS-FINBRIDGE-SOURCE-FACT-REF-009; Billium `a3910f4` DatabaseFeedPartitions | `missed_wakeup_pull_ack_and_archive` использует продавца и счёт вектора 009 в тестовой среде. После 10400 обе точки pull возвращают один и тот же конверт на 10450, повтор ack сохраняет 10450, а подписанный manifest подтверждает байты автономного файла. |
| P7.1a · Billium `a3910f4` · HTTP OpenAPI, `routes/http.php`, `CompositionTest`, `RequestAccess` | `php_route_matrix` сверяет методы, пути, схемы, статусы и условия регистрации 24 маршрутов. `billium-server --openapi` дважды выдаёт одинаковые байты. Бинарник подключает PostgreSQL для ledger-only и embedded-commerz. `signed_observation_status_and_recovery` проверяет прохождение подписанных запросов, восстановление квитанции и ошибки повторной аллокации через бинарник и PG 19. В сборке сервера на исходном SHA отсутствует wiring payment/feed/commercial; эти маршруты регистрируются в API при подключении соответствующих портов хоста. |
