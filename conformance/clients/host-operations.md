# Migrating host-only calls from PHP Billium

The source is Billium revision a3910f4. The PHP manifests under packages/*/resources/contracts and packages/core/modules/*/resources/contracts enumerate library DTOs and SPI alongside application calls.

## Access and retry

Enable the required grant under host_operations in BILLIUM_HOST_CONFIG. The commercial, receivables and documents grants default to false. The configured key authenticates one tenant, installation, seller and environment. Use operator-specific verification keys for module lifecycle. Export the [host OpenAPI](../../contracts/openapi/host-operations.json) using billium-server --host-openapi. Rendering uses the [embedded document contract](../../contracts/openapi/documents.yaml).

Send a signed JSON POST to /billium/v1/sellers/{sellerRef}/ followed by the appropriate suffix. In the body include schema, installationRef, environment and sellerRef. Sign the JCS body and verify the server signature on the response. Place operation and input inside command or query as indicated below. On commands, include commandKey in the envelope. If supplied, Idempotency-Key must match commandKey. After a timeout resend the same scoped command, input and key. The signed billium.host.receipt.v1 returns receiptRef, receiptClass, replayed and the result. Queries omit the key.

| Suffix and request schema | Authority | Result |
| --- | --- | --- |
| commercial-commands, commercial.command.v1 | commercial seller | Publication, rating, revision, occurrence, correction or sponsored booking receipt |
| commercial-queries, commercial.query.v1 | commercial seller | commercial.result.v1 containing price, quote, replay, occurrence and amendments, correction history or booking |
| receivable-commands, ledger.receivable.command.v1 | receivables seller and adopted financial session | Ledger receipt |
| legal-document-commands, documents.legal.command.v1 | documents seller and adopted financial session | Registration, approved basis or issuance receipt |
| legal-document-queries, documents.legal.query.v1 | documents seller | documents.legal.result.v1 containing issued document or number journal |
| document-commands, documents.command.v1 | Embedded document principal and adopted financial session | Ready artifact or queued delivery |
| queries, billium.query.v1 | Embedded document principal for readRender | documents.render.read.v1 containing the scoped temporary URL |
| module-transitions, platform.module.transition.v1 | Embedded installation operator | Receipt with the complete transition journal |
| module-queries, platform.module.query.v1 | Embedded installation operator | platform.module.result.v1 containing state and generation, or the preview |

## Commercial calls

| PHP source call | HTTP operation, input and migration |
| --- | --- |
| PriceVersionStore::publish/find | publishPrice with PriceVersion. Read it with readPrice and PriceKey (priceRef and decimal-string version). |
| RatingQuoter::quote | quotePrice with {key, input}. The inner input takes optional exact decimal quantity and commitmentBasis. The result includes the exact amount and rounded subtotal. |
| RatingBooking::book and RatingQueries::replay | bookRating with BookRatingInput. Pass the returned run reference as the string input to replayRating. |
| AgreementRevisionCommit::preview/commit and OccurrenceService::applyScheduleRevision | quotePeriod with {terms, ordinal}. Carry its digest and ordinal into applyScheduleRevision (ApplyScheduleRevision), together with the expected prior revision when replacing one. |
| OccurrenceService::ensureOccurrence/ensureBillingOccurrence and RatingBooking::prepareObligation | ensureOccurrence with EnsureOccurrence. Pass the schedule and pinned revision, period ordinal and approved tax and rating inputs. The command books the occurrence and its billing result atomically. |
| RatingCorrection::prepare/apply for late usage | correctOccurrenceUsage with CorrectOccurrenceUsage. First read readOccurrenceCorrections with the parent occurrence reference, then supply the expected basis and replacement usage revision. |
| ScheduleQueries::occurrence/correctionHead | readOccurrence and readOccurrenceCorrections with the occurrence reference as a string. |
| Sponsored base and customer add-on | bookSponsoredSlot with BookSponsoredSlot books both bill-to legs atomically. Pass the returned ULID to readSponsoredSlot. |

The operation inputs are the existing types from billium-rating and billium-schedule. Resolve attribution and tax evidence through the owning ports before sending inputs that require frozen evidence.

## Receivables and documents

| PHP source call | HTTP operation, input and migration |
| --- | --- |
| Ledger::recordObligation/adjustObligation/createInvoice/declareSettlementIntent/allocate/reverseAllocation/markUncollectible/recordCustomerCredit | The same camelCase operation on receivable-commands takes the corresponding billium-ledger input. Use string minor units for monetary inputs. |
| Ledger::issueInvoice/issueCreditNote for ledger-only issuance | issueInvoice or issueCreditNote with IssueInvoice or IssueCreditNote. Where numbering is required, use the atomic legal issuance operation below. |
| LedgerIssuePolicy::issue, LegalDocumentIssuer::issueInvoiceDocument and DocumentCorrectionService::issueCreditNote with numbering | issueInvoiceDocument with IssueInvoiceDocument, or issueDocumentCreditNote with IssueDocumentCreditNote. Each atomically joins numbering and its ledger mutation. |
| DocumentProfileRegistry::register and DocumentSeriesRegistry::createSeries | registerProfile with DocumentProfile and createSeries with DocumentSeries. The receipts identify the profile version or series period. |
| DocumentFinalizationService::finalizeWithTaxPort and staged finalization | Resolve tax through the owning port, then send approveFinalization with a complete DocumentFinalization. Use the resulting approvedSnapshotDigest in legal issuance. |
| LegalDocumentQueries::find/numberJournal | readLegalDocument with the document ULID as a string, or readNumberJournal with {seriesRef, periodKey}. Keep the native document reference returned by issuance. |
| DocumentCorrectionService::recordWriteOff for its ledger effect | recordWriteOff with RecordWriteOff. |
| DocumentRenderService::requestRender/executeRender/attachRenderResult | Pass requestRender with RequestRender to router_with_documents. It sequences request admission, the host SPI and attachment. For this existing endpoint put idempotencyKey in the body and omit the idempotency header. |
| TrackableDocumentDelivery::recordAttempt | Send recordDeliveryAttempt to that same endpoint with renderRequestRef. The embedded delivery SPI configures the channel. |
| DocumentRenderService::readRender/dispatchReadRenderQuery | Sign the [legacy fixture](read-render.json), replacing the fixture document reference with the native ULID, and POST it to queries. Read result.blobRef, outputDigest, contentType, byteSize, temporaryUrl and expiresAt. The response specifies Cache-Control no-store. legalDocumentRef also works as a selector alias and the template, locale and lifetime have PHP defaults. |

Use PgDocumentRendering with the embedded host's renderer, scoped storage, delivery and tax adapters. The fixture follows the request in the pinned DocumentRenderTest::test_read_render_auth_ttl_expiry_query_and_disabled_renderer_history_read. Retain the document reference from issuance or resolve a migrated opaque alias to its native ULID before transport.

Laravel hosts can resolve `Billium\Laravel\LedgerClient` through package discovery. Replace `LedgerIssuePolicy::issue` or `LegalDocumentIssuer::issueInvoiceDocument` with `issueInvoiceDocument($commandKey, IssueInvoiceDocument $issue)` for a numbered invoice over an approved basis. Replace `LegalDocumentQueries::find` with `readLegalDocument($legalDocumentRef)`; the DTO follows the Rust result and carries its native reference, string revisions, exact minor-unit totals and UTC issuance time. Use the existing HTTP operations above for draft preparation, credit notes and the number journal. [Laravel installation and smoke](../../bridges/billium-laravel/README.md)

## Module lifecycle

Mount billium_api::module_lifecycle_routes on an operator listener. Pass an operator-only verification key map, an authenticated actor identity and the owning modules' transactional ModuleTransitionEvidence implementation. The grant covers the tenant and installation, including all its modules. The seller URL and body still identify the preconfigured principal.

| PHP source call | Migration |
| --- | --- |
| ModuleStateReader::read | Query {"operation":"read","input":"documents"} for state and decimal-string generation. |
| ModuleTransitionPlanner::previewTransition/previewUninstall | Query preview with {moduleId,target,evidenceRef}. Omit target for an uninstall preview. Review blockers, cascade and stillServed. |
| Installation::transitionModule | Put {moduleId,target,expectedGeneration,evidenceRef,reason,cascadeModules} directly in command. Use the prior state generation and reviewed cascade. PostgreSQL rechecks generation and evidence inside the transaction. |
| Installation session custody and authority handoff | The embedded host provisions and supplies its adopted session and authority. Existing recovery and handoff tooling retains ownership of those operations. |

Existing HTTP paths for payments, ledger queries, usage, collection authorization, recovery and feed follow the [legacy HTTP contract](../../contracts/openapi/legacy-http.json) and its composition rules. Fiscal host calls use [the fiscal router](../../contracts/openapi/fiscal.yaml). Store and transaction participants, driver contracts, pure functions and DTOs remain implementation and extension interfaces. Host implementations use the owning typed Rust ports in their existing command boundaries.

## Pending release parity

The live Rust adapters cover approved immutable issuance. PHP also exposes closing documents, display metadata updates, void/reissue, positive legal correction, draft revision, delivery transitions and orphan cleanup. The ledger write-off route covers the ledger effect. PHP schedule cancellation, materialize-next and specialized contract lookups lack equivalent scoped adapters at the base SHA. Match any production uses of these calls against the owning implementations and PHP fixtures during the release parity audit. Clients that deserialize the entire PHP ReadRenderResult DTO need compatibility for its documentRevision, renderRevision and integer byteSize fields.
