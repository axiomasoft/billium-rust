<?php

declare(strict_types=1);

namespace Billium\Laravel\Wire;

use InvalidArgumentException;
use SensitiveParameter;
use UnexpectedValueException;

/** @internal */
final readonly class SignatureKeys
{
    public const string HEADER = 'X-Axioma-Wire-Signature';
    private string $secretKey;
    /** @var non-empty-string */
    private string $publicKey;

    public function __construct(
        private string $signingKid,
        #[SensitiveParameter] string $seedHex,
        private string $verificationKid,
        string $publicKeyHex,
        private string $messageKind,
    ) {
        foreach ([$signingKid, $verificationKid] as $kid) {
            if (preg_match('/\A[\x21-\x3a\x3c-\x7e]+\z/', $kid) !== 1) {
                throw new InvalidArgumentException('Invalid Billium signature key ID.');
            }
        }
        $seed = self::keyBytes($seedHex, SODIUM_CRYPTO_SIGN_SEEDBYTES);
        $this->secretKey = sodium_crypto_sign_secretkey(sodium_crypto_sign_seed_keypair($seed));
        $this->publicKey = self::keyBytes($publicKeyHex, SODIUM_CRYPTO_SIGN_PUBLICKEYBYTES);
    }

    public function sign(string $canonical): string
    {
        $signature = sodium_crypto_sign_detached($canonical, $this->secretKey);
        return "ed25519;kid={$this->signingKid};sig=".self::encode($signature);
    }

    /** @param array<string|null> $headers */
    public function verify(string $bytes, array $headers): JsonObject
    {
        $prefix = "ed25519;kid={$this->verificationKid};sig=";
        $header = reset($headers);
        if (count($headers) !== 1 || !is_string($header) || !str_starts_with($header, $prefix)) {
            throw new UnexpectedValueException("Invalid Billium {$this->messageKind} signature header.");
        }
        $encoded = substr($header, strlen($prefix));
        $signature = preg_match('/\A[A-Za-z0-9_-]{86}\z/', $encoded) === 1
            ? base64_decode(strtr($encoded, '-_', '+/'), true)
            : false;
        if ($signature === false || strlen($signature) !== SODIUM_CRYPTO_SIGN_BYTES || self::encode($signature) !== $encoded
            || !sodium_crypto_sign_verify_detached($signature, $bytes, $this->publicKey)) {
            throw new UnexpectedValueException("Invalid Billium {$this->messageKind} signature.");
        }

        return JsonObject::fromCanonicalJson($bytes);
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
