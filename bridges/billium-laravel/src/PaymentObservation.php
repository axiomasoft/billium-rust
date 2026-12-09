<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;

/** An immutable payment.observation.v1 prepared by the observation source. */
final readonly class PaymentObservation
{
    private function __construct(
        public string $bytes,
        public string $installationRef,
        public string $environment,
        public string $sellerRef,
        public string $operationRef,
    ) {}

    public static function fromCanonicalJson(string $bytes): self
    {
        $body = JsonObject::fromCanonicalJson($bytes);
        $body->expect('schema', 'payment.observation.v1');
        $body->integer('sourceSequence');
        $body->integer('operationRevision');

        return new self(
            $bytes,
            $body->string('installationRef'),
            $body->string('environment'),
            $body->string('sellerRef'),
            $body->string('operationRef'),
        );
    }
}
