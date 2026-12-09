<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

final readonly class ObservationCustody
{
    private function __construct(public string $status, public string $code, public string $digest) {}

    /** @internal */
    public static function decode(JsonObject $body): self
    {
        return new self($body->string('custodyStatus'), $body->string('code'), $body->string('digest'));
    }
}
