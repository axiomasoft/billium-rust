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
    private const string HEADER = 'X-Axioma-Wire-Signature';
    private string $clientKey;
    /** @var non-empty-string */
    private string $serverKey;

    public function __construct(
        private Factory $http,
        private string $origin,
        private string $clientKid,
        #[SensitiveParameter] string $clientSeedHex,
        private string $serverKid,
        string $serverKeyHex,
    ) {
        $url = parse_url($origin);
        if (!is_array($url) || !in_array($url['scheme'] ?? null, ['http', 'https'], true)
            || !isset($url['host']) || !in_array($url['path'] ?? '', ['', '/'], true)
            || array_intersect(['user', 'pass', 'query', 'fragment'], array_keys($url)) !== []) {
            throw new InvalidArgumentException('Expected a Billium HTTP origin.');
        }
        foreach ([$clientKid, $serverKid] as $kid) {
            if (preg_match('/\A[\x21-\x3a\x3c-\x7e]+\z/', $kid) !== 1) {
                throw new InvalidArgumentException('Invalid Billium signature key ID.');
            }
        }

        $seed = self::keyBytes($clientSeedHex, SODIUM_CRYPTO_SIGN_SEEDBYTES);
        $this->clientKey = sodium_crypto_sign_secretkey(sodium_crypto_sign_seed_keypair($seed));
        $this->serverKey = self::keyBytes($serverKeyHex, SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES);
    }

    /** @return array{int, JsonObject} */
    public function post(string $path, string $canonical, ?string $commandKey = null): array
    {
        $signature = sodium_crypto_sign_detached($canonical, $this->clientKey);
        $request = $this->http
            ->withoutRedirecting()
            ->connectTimeout(2)
            ->timeout(3)
            ->accept('application/json, application/problem+json')
            ->withHeader(self::HEADER, "ed25519;kid={$this->clientKid};sig=".self::encode($signature))
            ->withBody($canonical, 'application/json');
        if ($commandKey !== null) {
            if (preg_match('/\A[\x21-\x7e]{1,200}\z/', $commandKey) !== 1) {
                throw new InvalidArgumentException('Expected an HTTP-safe Billium command key.');
            }
            $request->withHeader('Idempotency-Key', $commandKey);
        }
        $response = $request->post(rtrim($this->origin, '/').$path);

        $headers = $response->toPsrResponse()->getHeader(self::HEADER);
        $prefix = "ed25519;kid={$this->serverKid};sig=";
        $header = $headers[0] ?? '';
        if (count($headers) !== 1 || !str_starts_with($header, $prefix)) {
            throw new UnexpectedValueException('Invalid Billium response signature header.');
        }
        $encoded = substr($header, strlen($prefix));
        $signature = preg_match('/\A[A-Za-z0-9_-]{86}\z/', $encoded) === 1
            ? base64_decode(strtr($encoded, '-_', '+/'), true)
            : false;
        $bytes = $response->body();
        if ($signature === false || strlen($signature) !== SODIUM_CRYPTO_SIGN_BYTES || self::encode($signature) !== $encoded
            || !sodium_crypto_sign_verify_detached($signature, $bytes, $this->serverKey)) {
            throw new UnexpectedValueException('Invalid Billium response signature.');
        }

        $document = JsonObject::fromCanonicalJson($bytes);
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

    private static function encode(string $bytes): string
    {
        return sodium_bin2base64($bytes, SODIUM_BASE64_VARIANT_URLSAFE_NO_PADDING);
    }

    /** @return non-empty-string */
    private static function keyBytes(#[SensitiveParameter] string $hex, int $length): string
    {
        if (preg_match('/\A[0-9a-fA-F]+\z/', $hex) !== 1 || strlen($hex) !== $length * 2) {
            throw new InvalidArgumentException('Invalid Billium Ed25519 key encoding.');
        }

        $bytes = sodium_hex2bin($hex);
        if ($bytes === '') {
            throw new InvalidArgumentException('Empty Billium Ed25519 key.');
        }

        return $bytes;
    }
}
