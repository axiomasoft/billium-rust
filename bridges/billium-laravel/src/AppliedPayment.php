<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class AppliedPayment
{
    private function __construct(
        public int $revision,
        public string $state,
        public MoneyWire $requested,
        public MoneyWire $authorizedTotal,
        public MoneyWire $capturedTotal,
        public MoneyWire $refundedTotal,
        public MoneyWire $allocated,
        public MoneyWire $unallocated,
    ) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self(
            $body->integer('revision'),
            $body->string('state'),
            MoneyWire::decode($body->object('requested')),
            MoneyWire::decode($body->object('authorizedTotal')),
            MoneyWire::decode($body->object('capturedTotal')),
            MoneyWire::decode($body->object('refundedTotal')),
            MoneyWire::decode($body->object('allocated')),
            MoneyWire::decode($body->object('unallocated')),
        );
    }
}
