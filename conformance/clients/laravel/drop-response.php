<?php

declare(strict_types=1);

use Illuminate\Http\Client\Factory;
use Psr\Http\Message\ResponseInterface;

// Terminate the client at the HTTP boundary after commit, before DTO decoding.
// Only the test supervisor sees the original identity for the replay assertion.
function dropCommittedResponse(Factory $http, string $schema): void
{
    $http->globalResponseMiddleware(static function (ResponseInterface $response) use ($schema): never {
        $body = json_decode((string) $response->getBody(), true, flags: JSON_THROW_ON_ERROR);
        if ($response->getStatusCode() !== 200 || $body['schema'] !== $schema || $body['replayed'] !== false) {
            throw new RuntimeException('Expected an original committed receipt before disconnect.');
        }
        fwrite(STDOUT, $body['receiptRef']."\n");
        exit(0);
    });
}
