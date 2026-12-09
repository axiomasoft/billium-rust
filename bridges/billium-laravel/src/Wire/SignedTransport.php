<?php

declare(strict_types=1);

namespace Billium\Laravel\Wire;

use Billium\Laravel\ProblemException;
use Illuminate\Http\Client\Factory;
use InvalidArgumentException;
use SensitiveParameter;
use UnexpectedValueException;

/** @internal */
final readonly class SignedTransport
{
    private SignatureKeys $keys;

    public function __construct(
        private Factory $http,
        private string $origin,
        string $clientKid,
        #[SensitiveParameter] string $clientSeedHex,
        string $serverKid,
        string $serverKeyHex,
    ) {
        $url = parse_url($origin);
        if (!is_array($url) || !in_array($url['scheme'] ?? null, ['http', 'https'], true)
            || !isset($url['host']) || !in_array($url['path'] ?? '', ['', '/'], true)
            || array_intersect(['user', 'pass', 'query', 'fragment'], array_keys($url)) !== []) {
            throw new InvalidArgumentException('Expected a Billium HTTP origin.');
        }
        $this->keys = new SignatureKeys($clientKid, $clientSeedHex, $serverKid, $serverKeyHex, 'response');
    }

    /** @return array{int, JsonObject} */
    public function post(string $path, string $canonical, ?string $commandKey = null): array
    {
        $request = $this->http
            ->withoutRedirecting()
            ->connectTimeout(2)
            ->timeout(3)
            ->accept('application/json, application/problem+json')
            ->withHeader(SignatureKeys::HEADER, $this->keys->sign($canonical))
            ->withBody($canonical, 'application/json');
        if ($commandKey !== null) {
            if (preg_match('/\A[\x21-\x7e]{1,200}\z/', $commandKey) !== 1) {
                throw new InvalidArgumentException('Expected an HTTP-safe Billium command key.');
            }
            $request->withHeader('Idempotency-Key', $commandKey);
        }
        $response = $request->post(rtrim($this->origin, '/').$path);

        $bytes = $response->body();
        $document = $this->keys->verify($bytes, $response->toPsrResponse()->getHeader(SignatureKeys::HEADER));
        $status = $response->status();
        $mediaType = strtolower(trim(explode(';', $response->header('Content-Type'), 2)[0]));
        if ($response->failed() && $mediaType === 'application/problem+json' && $document->integer('status') === $status) {
            throw new ProblemException($status, $document);
        }
        if (!$response->successful() || $mediaType !== 'application/json') {
            throw new UnexpectedValueException('Unexpected Billium HTTP response.');
        }

        return [$status, $document];
    }
}
