<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class PaymentStatus
{
    private function __construct(
        public string $paymentRef,
        public string $sourceAuthority,
        public string $projectionStatus,
        public ?AppliedPayment $applied,
        public MoneyWire $spendable,
    ) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        $applied = $body->optionalObject('applied');

        return new self(
            $body->string('paymentRef'),
            $body->string('sourceAuthority'),
            $body->string('projectionStatus'),
            $applied === null ? null : AppliedPayment::decode($applied),
            MoneyWire::decode($body->object('spendable')),
        );
    }
}
