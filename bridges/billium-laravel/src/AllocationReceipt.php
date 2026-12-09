<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class AllocationReceipt
{
    /** @param array<string, mixed> $body Opaque receipt payload from the server. */
    private function __construct(
        public string $receiptRef,
        public string $kind,
        public bool $replayed,
        public array $body,
        public string $digest,
    ) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self(
            $body->string('receiptRef'),
            $body->string('kind'),
            $body->boolean('replayed'),
            $body->object('body')->fields(),
            $body->string('digest'),
        );
    }
}
