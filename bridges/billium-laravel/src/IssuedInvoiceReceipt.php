<?php

declare(strict_types=1);

namespace Billium\Laravel;

final readonly class IssuedInvoiceReceipt
{
    public function __construct(
        public string $receiptRef,
        public bool $replayed,
        public LegalDocument $document,
    ) {}
}
