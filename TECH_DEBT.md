# Отложенные проверки Billium

## [PASS-2]

Запись содержит карточку/срез, пункт §6, проверяемое условие, ответственного и evidence закрытия.

## NOTE

Здесь рецензент фиксирует наблюдение, затронутый сценарий и основание для следующего решения.

- P3.4a product parity — PHP a3910f4 supports replacing the tax policy and crediting multiple invoices in one correction. Rust pins the original tax and issues a refusal when a single line cannot cover the full credit. The PG 19 matrix exercises both credit release modes and verifies the two invoice balances and correction history after refusal. See [commercial correction parity](conformance/commercial/corrections.md).

- [PASS-2] P4.1 PG19 and corrections — `crates/billium-store-pg/tests/document_numbering.rs:1`. Verify cumulative partial-credit tax allocation, positive correction, void/reissue, and linked act/UPD issuance against the donor.
- [PASS-2] P4.1 §6.4 — `plan/phases/phase-04-documents/P4.1-numbering.md:69`. Independent reviewer reruns §5 at the candidate SHA and records the result.

- [PASS-2] P4.2 §6.3 — `crates/billium-store-pg/src/adapters/documents/render_workflow.rs:1`. Reproduce timeout after upload and webhook replay with durable delivery transitions. Verify unchanged legal number and complete delivery history.
- [PASS-2] P4.2 PG19 — `crates/billium-store-pg/tests/document_numbering/render.rs:1`. Add restart and contention matrices around request, upload, attachment and relay. Exercise the full paired FORCE RLS matrix and signed HTTP authorization.
- [PASS-2] P3.4a §6a.3 — `crates/billium-store-pg/src/adapters/schedule/correction.rs:23`. Сверить с PHP два повтора и возврат после смены цены, смену налоговой политики, распределение отрицательного delta по нескольким требованиям/счетам и release policies. PASS‑1 фиксирует исходный налог и проводит отрицательный delta по одной достаточной строке выпущенного счёта.
- [PASS-2] P3.4a PG19 — `crates/billium-store-pg/tests/usage_correction_smoke.rs:98`. Воспроизвести рестарт вокруг commit, гонку разных ключей и замены head usage, устаревшие predecessor pins и изоляцию tenant/seller и владельца под FORCE RLS.
- [PASS-2] P3.4a §6a.4 — `plan/phases/phase-03-commercial/P3.4-commercial-corrections.md:81`. Независимый ревьюер повторяет §5a на SHA кандидата и прикладывает SHA, команду и результат к карточке.
- [PASS-2] P4.2 §6.3 — `crates/billium-store-pg/src/adapters/documents/render_workflow.rs:1`. Retain and query complete document delivery history, including signed and rejected external envelopes.
- [PASS-2] P4.2 donor edges — `crates/billium-store-pg/src/adapters/documents/render.rs:1`. Reproduce stale revision attachment, orphan retention/pin and cleanup races, asset allow-list and diagnostics redaction, and grant expiry from DocumentRenderTest.
- [PASS-2] P4.2 §6.4 — `plan/phases/phase-04-documents/P4.2-rendering.md:66`. Independent reviewer reruns §5 at the candidate SHA and records the result.

- [PASS-2] P5.1a §6a.4 — `plan/phases/phase-05-execution/P5.1-execution-admission.md:81`. Independent reviewer reruns §5a on the candidate SHA and records the result.

- [PASS-2] P5.1b §6b.4 — `plan/phases/phase-05-execution/P5.1-execution-admission.md:91`. Independent reviewer reruns §5b at the candidate SHA and records the result.

- [PASS-2] P5.2a §6a.3 — `crates/billium-store-pg/src/adapters/execution/callback.rs:1`. Extend the immediate-charge reducer to child and cumulative material and verify changed source lineage across revisions.
- [PASS-2] P5.2a §6a.4 — `plan/phases/phase-05-execution/P5.2-evidence-repair.md:1`. Independent reviewer reruns §5a on the candidate SHA and records the result.
- [PASS-2] P5.4a §6a.4 — `plan/phases/phase-05-execution/P5.4-collection.md:81`. Independent reviewer reruns §5a on the candidate SHA and attaches the result.

- [PASS-2] P5.4b donor breadth — `crates/billium-collection/src/domain/dunning.rs:1`. Extend the reminder scheduler to the donor’s saved-method and mandate steps via P5.4a guards, decline and backoff policies, grace/read-only/renewal signals, and recurring-owner and generation edges.
- [PASS-2] P5.4b §6b.4 — `plan/phases/phase-05-execution/P5.4-collection.md:91`. Independent reviewer reruns §5b on the candidate SHA and attaches the result.

- [PASS-2] P5.2b §6b.4 — `plan/phases/phase-05-execution/P5.2-evidence-repair.md:91`. Independent reviewer reruns §5b at the candidate SHA and records the result.

- [PASS-2] P5.3 §6.3 — `crates/billium-store-pg/src/adapters/execution/fiscal/work.rs:17`. Проверить потерю ответа, поздний и повторный callback, коррекцию и повтор lookup по неизменному external ID. Воспроизвести рестарт и конкуренцию claim/finish на PG 19, усилить backoff и проверить изоляцию tenant/seller/namespace под FORCE RLS.
- [PASS-2] P6.1a §6a.3 — `crates/billium-finbridge/src/application/mod.rs:1`. Reproduce vector 009 redelivery at 99012 and same-ref changed economics at 99013, including the consumer's PAYLOAD_CONFLICT_SAME_FACT_REF classification.
- [PASS-2] P6.1a §6a.4 — `plan/phases/phase-06-finbridge/P6.1-accounting-facts.md:81`. Independent reviewer reruns §5a on the candidate SHA and records the result.
- [PASS-2] P5.3 §6.3 — `crates/billium-store-pg/src/adapters/execution/fiscal/work.rs:17`. Усилить политику backoff сверх текущего фиксированного интервала в 60 секунд.
- [PASS-2] P5.3 §6.3 — `crates/billium-store-pg/src/adapters/execution/fiscal/commands.rs:122`. Сверить исключительные эффекты и provenance, независимые версии политики коррекции и проекцию внешних подтверждений с закреплёнными PHP-сценариями.
- [PASS-2] P5.3 §6.4 — `plan/phases/phase-05-execution/P5.3-fiscal.md:66`. Независимый ревьюер воспроизводит §5 на SHA кандидата и прикладывает SHA, команду и итог.
