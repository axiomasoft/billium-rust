<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class LegalDocument
{
    private function __construct(
        public string $billiumLegalDocId,
        public string $legalDocumentRef,
        public string $documentType,
        public string $economicRef,
        public string $documentRevision,
        public ?string $originalLegalDocumentRef,
        public string $finalizationRef,
        public string $approvedSnapshotDigest,
        public string $seriesRef,
        public string $periodKey,
        public string $sequenceNumber,
        public string $legalNumber,
        public string $issuedAt,
        public MinorMoney $subtotal,
        public MinorMoney $tax,
        public MinorMoney $total,
        public string $receiptRef,
    ) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self(
            $body->string('billiumLegalDocId'),
            $body->string('legalDocumentRef'),
            $body->string('documentType'),
            $body->string('economicRef'),
            $body->string('documentRevision'),
            $body->optionalString('originalLegalDocumentRef'),
            $body->string('finalizationRef'),
            $body->string('approvedSnapshotDigest'),
            $body->string('seriesRef'),
            $body->string('periodKey'),
            $body->string('sequenceNumber'),
            $body->string('legalNumber'),
            $body->string('issuedAt'),
            MinorMoney::decode($body->object('subtotal')),
            MinorMoney::decode($body->object('tax')),
            MinorMoney::decode($body->object('total')),
            $body->string('receiptRef'),
        );
    }
}
