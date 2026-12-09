<?php

declare(strict_types=1);

namespace Billium\Laravel;

/** Issue an existing draft using an approved snapshot and a registered series. */
final readonly class IssueInvoiceDocument
{
    public function __construct(
        public string $legalDocumentRef,
        public string $documentRevision,
        public string $finalizationRef,
        public string $approvedSnapshotDigest,
        public string $seriesRef,
        public string $periodKey,
        public string $billingAccountRef,
        public string $invoiceRef,
        public ?int $expectedRevision = null,
    ) {}

    /** @internal
     * @return array{document: array<string, string>, ledger: array<string, string|int|null>}
     */
    public function fields(): array
    {
        return [
            'document' => [
                'legalDocumentRef' => $this->legalDocumentRef,
                'documentRevision' => $this->documentRevision,
                'finalizationRef' => $this->finalizationRef,
                'approvedSnapshotDigest' => $this->approvedSnapshotDigest,
                'seriesRef' => $this->seriesRef,
                'periodKey' => $this->periodKey,
            ],
            'ledger' => [
                'billingAccountRef' => $this->billingAccountRef,
                'invoiceRef' => $this->invoiceRef,
                'expectedRevision' => $this->expectedRevision,
            ],
        ];
    }
}
