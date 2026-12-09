# Отложенные проверки Billium

## [PASS-2]

Запись содержит карточку/срез, пункт §6, проверяемое условие, ответственного и evidence закрытия.

- [PASS-2] P0.1 §6.3 — `plan/phases/phase-00-foundation/P0.1-workspace-gate.md:69`. Исполнитель проверяет превышение бюджета, ошибку Clippy и пустой список пакетов во временном checkout. Для закрытия приложить три ненулевых кода выхода.
- [PASS-2] P0.1 §6.4 — `plan/phases/phase-00-foundation/P0.1-workspace-gate.md:70`. Независимый ревьюер cp1 повторяет §5 на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P0.2 §6.3 — `plan/phases/phase-00-foundation/P0.2-money-time.md:68`. Исполнитель сверяет полную матрицу MIN/MAX i64, произведений i128, переполнения, нулевого знаменателя, масштабов валют, частичного minor, UTC Z/offset и равных остатков с закреплёнными векторами. Для закрытия приложить результаты по векторам, включая проверку MoneyWire через codec P0.3.
- [PASS-2] P0.2 §6.4 — `plan/phases/phase-00-foundation/P0.2-money-time.md:69`. Независимый ревьюер cp1 повторяет §5 на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P0.3a §6a.3 — `plan/phases/phase-00-foundation/P0.3-wire-codec.md:80`. Исполнитель сверяет 440 JCS и seam-векторы, включая разные профили MoneyWire для FinBridge 009, дубликаты ключей, surrogate, небезопасные числа, отрицательный ноль и различие {} и []. Для закрытия приложить результаты по векторам.
- [PASS-2] P0.3a §6a.4 — `plan/phases/phase-00-foundation/P0.3-wire-codec.md:81`. Независимый ревьюер cp1 повторяет §5a на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P0.3b §6b.3 — `plan/phases/phase-00-foundation/P0.3-wire-codec.md:90`. Исполнитель проверяет перекрытие при ротации, неизвестный kid, привязку ключа к области и повтор исходного подписанного сообщения. Для закрытия приложить результаты каждого сценария.
- [PASS-2] P0.3b §6b.4 — `plan/phases/phase-00-foundation/P0.3-wire-codec.md:91`. Независимый ревьюер cp1 повторяет §5b на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P0.4a §6a.3 — `plan/phases/phase-00-foundation/P0.4-conformance-index.md:80`. Исполнитель меняет индексируемый исходник во временном workspace и фиксирует ненулевой выход `billium-ctx verify-freshness`, затем пересобирает индекс и проверяет восстановление.
- [PASS-2] P0.4a §6a.4 — `plan/phases/phase-00-foundation/P0.4-conformance-index.md:81`. Независимый ревьюер cp1 повторяет §5a на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P0.4b §6b.3 — `plan/phases/phase-00-foundation/P0.4-conformance-index.md:90`. Проверить отказ по pin после удаления публичного символа и смены specHash, воспроизвести архивный fixture с исходным expected.
- [PASS-2] P0.4b §6b.4 — `plan/phases/phase-00-foundation/P0.4-conformance-index.md:91`. Независимый ревьюер cp1 повторяет §5b на SHA кандидата и прикладывает SHA, команду и результат к карточке.
- [PASS-2] P0.4b PG19 — `crates/billium-testkit/src/adapters/pg19.rs:39`. На Docker-хосте проверить общий экземпляр при параллельном старте, завершение процесса-владельца и запуск новой установки. Базовая проверка подключения — `cargo test -p billium-testkit --test postgres_fixture -- --ignored`.

- [PASS-2] P1.1 §6.3 — `plan/phases/phase-01-platform/P1.1-tenant-storage.md:68`. На PG 19 проверить повторное использование сессий после rollback и restart, конкуренцию, обе политики и FORCE в каталоге, отсутствие контекста, SECURITY DEFINER и отказ на несовместимой версии PG. Приложить результаты под ролями владельца и billium_app.
- [PASS-2] P1.1 §6.4 — `plan/phases/phase-01-platform/P1.1-tenant-storage.md:69`. Независимый ревьюер cp1 повторяет §5 на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P1.2 §6.3 — `plan/phases/phase-01-platform/P1.2-atomic-receipts.md:68`. На PG 19 проверить гонку двух writers, остановку процесса и сервера до/после commit и возобновление многостраничного backfill при активном writer. Приложить число экономических записей, checkpoint, длительность блокировки и результаты повтора.
- [PASS-2] P1.2 §6.4 — `plan/phases/phase-01-platform/P1.2-atomic-receipts.md:69`. Независимый ревьюер cp1 повторяет §5 на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P1.3a §6a.3 — `crates/billium-store-pg/src/adapters/relay.rs:197`, `crates/billium-store-pg/src/adapters/inbox.rs:104`. На PG 19 проверить EXPLAIN под FORCE RLS с реалистичной очередью, конкурентный SKIP LOCKED, восстановление после падения relay до и после подтверждения, повторную доставку после рестарта PG и изоляцию чужого tenant/seller и владельца. Сверить смену lineage, коллизии партиций и порядок повторов зависимостей со сценариями PHP.
- [PASS-2] P1.3a §6a.4 — `plan/phases/phase-01-platform/P1.3-outbox-feed.md:81`. Независимый ревьюер cp1 повторяет scoped gate с базой `e646ecb` на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P1.3b §6b.3 — `crates/billium-store-pg/src/adapters/feed/bootstrap.rs:28`, `crates/billium-store-pg/src/adapters/feed/read.rs:26`. На PG 19 воспроизвести истечение lease, подмену selectionDigest, пропуск чужого scope при чтении lease, недоступный SnapshotSource, гонку prune/bootstrap, поздний commit меньшего xid и рестарт читателя с сохранённым курсором. Проверить replay-only после prune, повтор bootstrap после перезапуска и сохранность полного хвоста. Приложить результаты по каждому сценарию.
- [PASS-2] P1.3b §6b.4 — `plan/phases/phase-01-platform/P1.3-outbox-feed.md:91`. Независимый ревьюер cp1 повторяет scoped gate с базой `8c643c9` на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P1.4 §6.3 — `crates/billium-store-pg/src/adapters/authority.rs:236`, `crates/billium-store-pg/src/adapters/module_lifecycle.rs:155`. Проверить на PG 19 устаревшие epoch/generation, отсутствующие и неполные свидетельства, failed seed, recovery/retire с каскадом и блокерами, конкурентный reserve/retry по обе стороны cutover и после restart, изоляцию tenant/seller/environment/namespace под FORCE RLS. Сверить итоговые привязки, journal, квитанции и публикации.
- [PASS-2] P1.4 §6.4 — `plan/phases/phase-01-platform/P1.4-module-authority.md:69`. Независимый ревьюер cp1 повторяет scoped gate с базой `0baecee` на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P2.1a §6a.3 — `plan/phases/phase-02-ledger/P2.1-receivables.md:80`. На PG 19 сверить с PHP результаты конкурентного выпуска на пересекающихся строках, смешения валют и stale revision, изоляцию под FORCE RLS и восстановление до/после commit. Проверить отсутствие частичного долга, повторной публикации и потери исходной квитанции.
- [PASS-2] P2.1a §6a.4 — `plan/phases/phase-02-ledger/P2.1-receivables.md:81`. Независимый ревьюер cp2 повторяет §5a с базой `e8c8da1` на том же SHA и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P2.1b §6b.3 — `plan/phases/phase-02-ledger/P2.1-receivables.md:90`. На PG 19 воспроизвести рестарт между командами и конкурирующие корректировки. Сверить остатки, историю, квитанции и исходные факты до minor с PHP a3910f4. После подключения аллокаций P2.3 проверить reverse_allocations с реальным LIFO-освобождением.
- [PASS-2] P2.1b §6b.4 — `plan/phases/phase-02-ledger/P2.1-receivables.md:91`. Независимый ревьюер cp2 повторяет §5b на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P2.2 §6.3 — `plan/phases/phase-02-ledger/P2.2-observations.md:68`. На PG 19 воспроизвести рестарт и конкуренцию при custody/drain, replay с тем же и изменённым contentDigest, смену lineage, конфликт owner/proof и одинаковый operationRef у двух продавцов под FORCE RLS. Проверить квитанции, число публикаций, исходные байты, старые привязки и историю расхождений refund-basis/1 после смены базы сравнения.
- [PASS-2] P2.2 §6.4 — `plan/phases/phase-02-ledger/P2.2-observations.md:69`. Независимый ревьюер cp2 повторяет §5 с базой `69157c2` на SHA кандидата и прикладывает результат к карточке.

- [PASS-2] P3.1a §6a.3 — `crates/billium-usage/src/application/mod.rs:10`. Сверить позднюю поправку и BC-ENV-45 с политиками закреплённых ревизий: целое token с нулевой дробной частью, дробное token, максимальная разрядность и выход за неё.
- [PASS-2] P3.1a PG19 — `crates/billium-store-pg/tests/usage_admission.rs:96`. Воспроизвести рестарт и конкуренцию ACC-CON-12, конфликт при смене тела и гонку ревизий или source evidence. Сверить исходные байты, квитанцию, точные количества, публикации и изоляцию tenant/seller под FORCE RLS.
- [PASS-2] P3.1a §6a.4 — `plan/phases/phase-03-commercial/P3.1-usage.md:81`. Независимый ревьюер повторяет §5a с базой `457539b9` на SHA кандидата и прикладывает SHA, команду и результат к карточке.
- [PASS-2] P2.3 §6.3 — `crates/billium-store-pg/tests/settlements.rs:1`. Reproduce concurrent last-minor spending, refund/credit-note release races, crash/restart replay, retained over-capture, over-refund and discrepancy evidence versus confirmed cash, and FORCE RLS across tenant/seller/owner on PG 19.
- [PASS-2] P2.3 §6.4 — `plan/phases/phase-02-ledger/P2.3-settlements.md:69`. Independent cp2 reviewer reruns §5 at the candidate SHA and records the result on the card.

- [PASS-2] P3.1b §6b.3 — `crates/billium-usage/src/application/aggregation.rs:12`. Воспроизвести границу окна, неполный источник и замену ревизии по PHP-векторам. Зарегистрировать reducer v2 и проверить replay ранее сохранённого v1.
- [PASS-2] P3.1b PG19 — `crates/billium-store-pg/src/adapters/usage/aggregate.rs:24`. Воспроизвести рестарт и гонки freeze/admission рядом с commit и обновлением evidence, stale head и межтенантную изоляцию под FORCE RLS.
- [PASS-2] P3.1b §6b.4 — `plan/phases/phase-03-commercial/P3.1-usage.md:91`. Независимый ревьюер повторяет §5b с базой `52ff8899` на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P3.2a §6a.3 — `crates/billium-rating/src/application/mod.rs:8`. Повторить расчёт по опубликованной v1 после публикации per_unit@2. Расширить векторы для валют, предельной точности и явных режимов округления.
- [PASS-2] P3.2a PG19 — `crates/billium-store-pg/tests/pricing_smoke.rs:51`. Проверить восстановление после рестарта, гонки публикации одной редакции под тем же и разными ключами, откат публикации и квитанции, межтенантную изоляцию и ограничения FORCE RLS.
- [PASS-2] P3.2a §6a.4 — `plan/phases/phase-03-commercial/P3.2-pricing.md:81`. Независимый ревьюер повторяет §5a с базой `2015143a` на SHA кандидата и прикладывает SHA, команду и результат к карточке.
- [PASS-2] P2.4b §6b.3 — `bridges/billium-laravel/tests/smoke.php:18`. Из другого PHP-процесса повторить доставку исходных байтов после потери ответа и рестарта PG 19, проверить единственный эффект и исходную квитанцию при конкурентном повторе. Воспроизвести 202 и запустить PHPStan/PHPUnit в изолированном Composer-хосте.
- [PASS-2] P2.4b §6b.4 — `plan/phases/phase-02-ledger/P2.4-ledger-pilot.md:92`. Независимый ревьюер cp2 повторяет §5b на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P3.2b §6b.3 — `crates/billium-rating/src/domain/proration.rs:65`. Сверить високосную дату, частичный период на переходе DST, отрицательную корректировку и неизменность замороженной цены в матрице исходных сценариев PHP.
- [PASS-2] P3.2b PG19 — `crates/billium-store-pg/src/adapters/rating.rs:24`. Воспроизвести рестарт вокруг commit, гонки бронирования и замены ревизии источника, изоляцию tenant/seller и обе политики FORCE RLS под billium_app.
- [PASS-2] P3.2b §6b.4 — `plan/phases/phase-03-commercial/P3.2-pricing.md:91`. Независимый ревьюер повторяет §5b с базой `85cfcd2` на SHA кандидата и прикладывает SHA, команду и результат к карточке.

- [PASS-2] P3.3 §6.3 — `crates/billium-store-pg/src/adapters/schedule/occurrence.rs:30`. Reproduce PG 19 restart on either side of publication, competing ensures and revision CAS, and changed-calendar overlap under FORCE RLS. Check one rated basis, one financial effect and the byte-identical original servicePeriod.
- [PASS-2] P3.3 donor edges — `crates/billium-schedule/src/domain/calendar.rs:93`. Run the full calendar gap/fold matrix and characterize effective-date pause/resume, planned supersession, proration lineage, alternate no-charge policies and legacy ensure.v1/v2 transport pinning. This slice exposes the typed financial root.
- [PASS-2] P3.3 §6.4 — `plan/phases/phase-03-commercial/P3.3-schedule.md:69`. Independent reviewer reruns §5 at the candidate SHA and records its result on the card.

## NOTE

Здесь рецензент фиксирует наблюдение, затронутый сценарий и основание для следующего решения.

- [PASS-2] P2.4a — crates/billium-server/tests/ledger_http.rs:1 — §6a.3 exercise HTTP 202, foreign credentials/sellers, RFC 9457 errors and lost-response replay across PG 19 restart and concurrent submissions.
- [PASS-2] P2.4a — plan/phases/phase-02-ledger/P2.4-ledger-pilot.md:1 — §6a.4 independent reviewer reproduces the scoped gate on the candidate SHA at CP2.

- [PASS-2] P4.1 §6.3 — `crates/billium-store-pg/src/adapters/documents/issue.rs:1`. Reproduce PHP imported numbering history and the 600005/600006 legacy constraint validation before moving a live series. Compare rollback and restart replay with the PHP characterization.
- [PASS-2] P4.1 PG19 and corrections — `crates/billium-store-pg/tests/document_numbering.rs:1`. Extend the two-issuer smoke to restart, cross-tenant RLS and contention matrices. Verify draft revision and tax-snapshot CAS, cumulative partial-credit tax allocation, positive correction, void/reissue, and linked act/UPD parity from the donor.
- [PASS-2] P4.1 §6.4 — `plan/phases/phase-04-documents/P4.1-numbering.md:69`. Independent reviewer reruns §5 at the candidate SHA and records the result.

- [PASS-2] P3.4a §6a.3 — `crates/billium-store-pg/src/adapters/schedule/correction.rs:23`. Сверить с PHP два повтора и возврат после смены цены, смену налоговой политики, распределение отрицательного delta по нескольким требованиям/счетам и release policies. PASS‑1 фиксирует исходный налог и проводит отрицательный delta по одной достаточной строке выпущенного счёта.
- [PASS-2] P3.4a PG19 — `crates/billium-store-pg/tests/usage_correction_smoke.rs:98`. Воспроизвести рестарт вокруг commit, гонку разных ключей и замены head usage, устаревшие predecessor pins и изоляцию tenant/seller и владельца под FORCE RLS.
- [PASS-2] P3.4a §6a.4 — `plan/phases/phase-03-commercial/P3.4-commercial-corrections.md:81`. Независимый ревьюер повторяет §5a на SHA кандидата и прикладывает SHA, команду и результат к карточке.
- [PASS-2] P4.2 §6.3 — `crates/billium-store-pg/src/adapters/documents/render_workflow.rs:1`. Reproduce timeout after upload and webhook replay with durable delivery transitions. Verify unchanged legal number and complete delivery history.
- [PASS-2] P4.2 PG19 — `crates/billium-store-pg/tests/document_numbering/render.rs:1`. Add restart and contention matrices around request, upload, attachment and relay. Exercise the full paired FORCE RLS matrix and signed HTTP authorization.
- [PASS-2] P4.2 donor edges — `crates/billium-store-pg/src/adapters/documents/render.rs:1`. Reproduce stale revision attachment, orphan retention/pin and cleanup races, asset allow-list and diagnostics redaction, and grant expiry from DocumentRenderTest.
- [PASS-2] P4.2 §6.4 — `plan/phases/phase-04-documents/P4.2-rendering.md:66`. Independent reviewer reruns §5 at the candidate SHA and records the result.

- [PASS-2] P5.1a §6a.3 — `crates/billium-store-pg/tests/execution_admission.rs:1`. Race the last minor and credential/route rotation against an active intent. Verify frozen account, route and lease, crash/restart replay and tenant/seller RLS on PG 19.
- [PASS-2] P5.1a §6a.4 — `plan/phases/phase-05-execution/P5.1-execution-admission.md:81`. Independent reviewer reruns §5a on the candidate SHA and records the result.
- [PASS-2] P3.4b §6b.3 — `conformance/commercial/negotiate_token_overage.dart:5`. Add refusal vectors for mismatched revision/hash, unit, ingress, strategy and each missing module. Verify entitlement and quota adjustment at the owning control plane.
- [PASS-2] P3.4b PG19 — `crates/billium-store-pg/tests/sponsored_slot_smoke.rs:45`. Reproduce restart at commit, concurrent assignment booking and late usage correction, and cross-tenant FORCE RLS. Cover zero overage, zero base and payer or price changes against the original period.
- [PASS-2] P3.4b §6b.4 — `plan/phases/phase-03-commercial/P3.4-commercial-corrections.md:88`. Independent reviewer reruns §5b at the candidate SHA and records its result on the card.

- [PASS-2] P5.1b §6b.3 — `crates/billium-store-pg/tests/execution_admission/provider.rs:1`. Reproduce restart after provider effect, competing workers, callback/lookup races, provider TTL expiry independent of worker lease and cross-scope FORCE RLS.
- [PASS-2] P5.1b §6b.4 — `plan/phases/phase-05-execution/P5.1-execution-admission.md:91`. Independent reviewer reruns §5b at the candidate SHA and records the result.

- [PASS-2] P5.2a §6a.3 — `crates/billium-store-pg/src/adapters/execution/callback.rs:1`. Exercise incomplete identity, changed source lineage, out-of-order material, unknown originals and retained-frame repair. Extend the immediate-charge reducer to child and cumulative material.
- [PASS-2] P5.2a PG19 — `crates/billium-store-pg/tests/callback_custody.rs:1`. Cover restart between custody and reduction, competing reducers, callback versus provider lookup and cross-tenant/seller RLS.
- [PASS-2] P5.2a §6a.4 — `plan/phases/phase-05-execution/P5.2-evidence-repair.md:1`. Independent reviewer reruns §5a on the candidate SHA and records the result.
- [PASS-2] P5.4a §6a.3 — `crates/billium-store-pg/src/adapters/collection/egress.rs:1`. Reproduce the revocation/dispatch barrier from ConsentGuardRaceScenario, restart at permit/egress boundaries, no-effect recovery after a revoked unsent permit, and original refund recovery after merchant rotation.
- [PASS-2] P5.4a PG19 and consent edges — `crates/billium-store-pg/tests/collection_consent.rs:1`. Exercise cross-tenant and cross-seller FORCE RLS, concurrent authorization, host cancellation/tombstone variants, expired/superseded bindings, monthly caps and refund-adjusted collectible balance against the donor.
- [PASS-2] P5.4a §6a.4 — `plan/phases/phase-05-execution/P5.4-collection.md:81`. Independent reviewer reruns §5a on the candidate SHA and attaches the result.

- [PASS-2] P5.4b §6b.3 — `crates/billium-store-pg/src/adapters/collection/dunning/work.rs:1`. Reproduce restart after claim and after lost transport ACK, lease expiry and stale completion races, and duplicate signal replay across a fresh worker. Verify seller and tenant FORCE RLS, concurrent polling, late ledger changes and retry/horizon boundaries.
- [PASS-2] P5.4b donor breadth — `crates/billium-collection/src/domain/dunning.rs:1`. Extend the reminder lane to the donor's saved-method and mandate execution/recovery via P5.4a guards, decline and backoff policies, grace/read-only/renewal signals, and recurring-owner and generation edge cases. Verify policy migration and operator override against the donor race and audit matrices.
- [PASS-2] P5.4b §6b.4 — `plan/phases/phase-05-execution/P5.4-collection.md:91`. Independent reviewer reruns §5b on the candidate SHA and attaches the result.

- [PASS-2] P5.2b §6b.3 — `crates/billium-store-pg/tests/reconciliation.rs:1`. Interrupt a multi-page review and restart after replay authorization commits. Race claims, callback material and independent egress retirement under cross-tenant/seller RLS. Verify cursor, retry deadline, original request identity and single invocation survive restart.
- [PASS-2] P5.2b §6b.4 — `plan/phases/phase-05-execution/P5.2-evidence-repair.md:91`. Independent reviewer reruns §5b at the candidate SHA and records the result.

- [PASS-2] P6.1a §6a.3 — `crates/billium-finbridge/src/application/mod.rs:1`. Reproduce vector 009 redelivery at 99012 and same-ref changed economics at 99013, including the consumer's PAYLOAD_CONFLICT_SAME_FACT_REF classification.
- [PASS-2] P6.1a §6a.4 — `plan/phases/phase-06-finbridge/P6.1-accounting-facts.md:81`. Independent reviewer reruns §5a on the candidate SHA and records the result.
- [PASS-2] P5.3 §6.3 — `crates/billium-store-pg/src/adapters/execution/fiscal/work.rs:17`. Проверить потерю ответа, поздний и повторный callback, коррекцию и повтор lookup по неизменному external ID. Воспроизвести рестарт и конкуренцию claim/finish на PG 19, усилить backoff и проверить изоляцию tenant/seller/namespace под FORCE RLS.
- [PASS-2] P5.3 §6.3 — `crates/billium-store-pg/src/adapters/execution/fiscal/commands.rs:122`. Сверить исключительные эффекты и provenance, независимые версии политики коррекции и проекцию внешних подтверждений с закреплёнными PHP-сценариями.
- [PASS-2] P5.3 §6.4 — `plan/phases/phase-05-execution/P5.3-fiscal.md:66`. Независимый ревьюер воспроизводит §5 на SHA кандидата и прикладывает SHA, команду и итог.
- [PASS-2] P6.1b — crates/billium-store-pg/src/adapters/accounting/mod.rs:1 — §6b.3 inject failures at each of the four writes, race/restart publishers on PG19, and backfill pre-export history in recovery with identical source identities.
- [PASS-2] P6.1b — crates/billium-store-pg/tests/receivables.rs:1 — §6b.4 independent reviewer reruns the scoped gate on the candidate SHA and records the result.

- [PASS-2] P6.2 · crates/billium-store-pg/src/adapters/accounting/cursors.rs:1 · §6.3. Exercise reversed writer commit order, interrupted ack response and restart, cross-seller isolation, and repeated archive ingestion against the consumer.
- [PASS-2] P6.2 · plan/phases/phase-06-finbridge/P6.2-cursor-export.md:1 · §6.4. Independent reviewer reproduces the full scoped gate on the candidate SHA and records the result.
- [PASS-2] P6.3 · crates/billium-store-pg/src/adapters/accounting/balance.rs:1 · §6.3. Compare checkpoints with an independent journal replay across restart, concurrent commits, two sellers and currencies. Verify alias parity and absent watermarks. Exercise P9.1 raw retention, quarantine and consumer deltas.
- [PASS-2] P6.3 · plan/phases/phase-06-finbridge/P6.3-balance-reconciliation.md:1 · §6.4. Independent reviewer reproduces the scoped gate on the candidate SHA and records the result.
- [PASS-2] P8.1a §6a.3 · crates/billium-store-pg/tests/history_import.rs:1 · Restart between observation_queued and ledger receipt, race same-revision conflicts, verify missing-parent quarantine and rollback under PG 19.
- [PASS-2] P8.1a §6a.4 · plan/phases/phase-08-migration/P8.1-history-import.md:1 · Independent reviewer reruns the full slice gate on the candidate SHA and records the result.

- [PASS-2] P7.1a · crates/billium-api/src/adapters/mod.rs:149 · §6a.3. Сверить 31 код и атрибуты, дубликаты заголовков, несовместимую версию, HTTP 202/409/423 и повторный поиск результата после retry.
- [PASS-2] P7.1a · crates/billium-store-pg/src/adapters/receivables/legacy_reallocation.rs:30 · Воспроизвести рестарт и конкуренцию повторной аллокации с новым возвратом и проверить PostgreSQL 19 FORCE RLS между продавцами и арендаторами.
- [PASS-2] P7.1a · plan/phases/phase-07-delivery/P7.1-http-surface.md:81 · §6a.4. Независимый ревьюер воспроизводит §5a на SHA кандидата и прикладывает результат к карточке.
- [PASS-2] P8.1b §6b.3 · crates/billium-server/tests/history_recovery.rs:1 · Exercise all source tables, lost lease, alternate schemas, archived attachments and interruption/concurrent resume at every checkpoint on PG 19.
- [PASS-2] P8.1b §6b.4 · plan/phases/phase-08-migration/P8.1-history-import.md:1 · Independent reviewer reproduces §5b on the candidate SHA and records the result.

- [PASS-2] P7.1b · conformance/clients/host-operations.md:68 · §6b.3. Reconcile remaining host-call gaps against recorded PHP scenarios and migrated host usage, including document revision metadata and direct PHP DTO compatibility.
- [PASS-2] P7.1b · crates/billium-server/tests/ledger_http.rs:198 · Exercise PG 19 restarts, concurrent replays and cross-tenant RLS for commercial, document and lifecycle routes.
- [PASS-2] P7.1b · plan/phases/phase-07-delivery/P7.1-http-surface.md:91 · §6b.4. Independent review reproduces §5b at the candidate SHA and records the result.

- [PASS-2] P7.2a · conformance/clients/laravel/issue-invoice.php:102 · §6a.3. Re-run the bridge PHP checks and donor minimal-host, verify the SQL, arithmetic and state-machine boundary, and replay archived serialized legacy requests against the migration map.
- [PASS-2] P7.2a · crates/billium-server/tests/laravel_documents.rs:20 · Reproduce a dropped issue response across Rust restart, competing Laravel retries and cross-seller lookup under PostgreSQL 19 FORCE RLS.
- [PASS-2] P7.2a · plan/phases/phase-07-delivery/P7.2-laravel-bridge.md:81 · §6a.4. Independent reviewer reproduces §5a at the candidate SHA and records the result.
- [PASS-2] P7.3 §6.3 · crates/billium-server/src/adapters/lifecycle.rs:1 · Restore a PG 19 backup in recovery, fence the predecessor, and exercise a shutdown with an active PgRelay claim, stale completion and concurrent takeover across restart.
- [PASS-2] P7.3 §6.3 · docs/operations/server.md:27 · Compare p95, throughput and SQL plans at identical load with the pinned PHP `billium.bench.query_plans.v1` scenarios.
- [PASS-2] P7.3 §6.3 · crates/billium-server/src/application/mod.rs:1 · Verify credential rollover and attachment changes during recovery. Exercise outgoing activation only with a real qualified WriterAdmission/payment driver and external retirement evidence.
- [PASS-2] P7.3 §6.4 · plan/phases/phase-07-delivery/P7.3-operations.md:69 · Independent reviewer reruns the full scoped gate on the candidate SHA and records the result.

- [PASS-2] P7.2b · crates/billium-server/tests/host_spi.rs:1 · §6b.3. Exercise callback loss/redelivery, missing bindings, signing key rotation and two tenants through real Laravel DI and Rust. Extend PG 19 coverage for concurrent dispatch recovery, lost replies, restarts and cross-tenant FORCE RLS.
- [PASS-2] P7.2b · plan/phases/phase-07-delivery/P7.2-laravel-bridge.md:91 · §6b.4. Independent reviewer reproduces §5b at the candidate SHA and records the result.

- [PASS-2] P8.2 · conformance/release_parity.py:26 · §6.3. Add crash/replay and provider-outage evidence to the shared CT corpus. Keep live provider and external qualification gates open until their owners supply evidence.
- [PASS-2] P8.2 · crates/billium-server/tests/history_recovery.rs:20 · §6.3. Run parallel tenants under PG 19 FORCE RLS, backup/restore and throughput comparisons at equal load against the pinned source.
- [PASS-2] P8.2 · conformance/import/parity.md:1 · §6.3. Close E2E-21/F14 with both sides' criteria. Compare the historical migration and N / N−1 client corpora through both live servers beyond the fast codec, profile and ownership checks.
- [PASS-2] P8.2 · plan/phases/phase-08-migration/P8.2-parity-gate.md:1 · §6.4. Independent reviewer reproduces §5 on the candidate SHA and records the result.

## P8.3 authority cutover

- [PASS-2] P8.3 · crates/billium-server/tests/authority_cutover.rs:1 · Run PG 19 restart, in-flight root drain and competing activation, expiry during lock wait, frozen evidence renewal and mismatched scope isolation matrices.
- [PASS-2] P8.3 · docs/release/authority-cutover.md:1 · §6.3. Obtain two independent reviews on one candidate and signed evidence, run a live payment/refund cycle and daily reconciliation, and prove roll-forward or reverse handoff after a target write. Obtain external PHP adoption and provider-retirement evidence before promoting beyond the single-installation rehearsal.
- [PASS-2] P8.3 · plan/phases/phase-08-migration/P8.3-authority-cutover.md:1 · §6.4. Independent reviewer reproduces §5 on the candidate SHA and records the result.
