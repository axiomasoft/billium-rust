<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class MinorMoney
{
    private function __construct(public string $minor, public string $currency) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self($body->string('minor'), $body->string('currency'));
    }
}
