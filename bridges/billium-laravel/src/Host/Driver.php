<?php

declare(strict_types=1);

namespace Billium\Laravel\Host;

use Billium\Laravel\Wire\JsonObject;
use stdClass;

interface Driver
{
    /**
     * Handle a provisioned SPI operation. Funds-moving drivers must pass the
     * supplied key to their provider and implement lookup without performing.
     */
    public function invoke(string $operation, JsonObject $input, ?string $idempotencyKey): stdClass|string|null;
}
