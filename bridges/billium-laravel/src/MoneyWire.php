<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class MoneyWire
{
    private function __construct(public string $amount, public string $currency) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self($body->string('amount'), $body->string('currency'));
    }
}
