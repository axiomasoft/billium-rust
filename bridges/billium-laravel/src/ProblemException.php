<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Billium\Laravel\Wire\JsonObject;
use RuntimeException;

/** An authenticated RFC 9457 error from Billium. */
final class ProblemException extends RuntimeException
{
    public readonly string $problemCode;
    public readonly bool $retryable;
    public readonly bool $sameKey;

    /** @var array<string, mixed> */
    public readonly array $problem;

    /** @internal */
    public function __construct(public readonly int $status, JsonObject $document)
    {
        parent::__construct($document->optionalString('detail') ?? $document->string('title'), $status);
        $this->problemCode = $document->string('code');
        $this->retryable = $document->boolean('retryable');
        $this->sameKey = $document->boolean('sameKey');
        $this->problem = $document->fields();
    }
}
