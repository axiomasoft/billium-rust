<?php

declare(strict_types=1);

use Billium\Laravel\ProblemException;
use Billium\Laravel\Wire\SignedTransport;
use Illuminate\Http\Client\Factory;
use PHPUnit\Framework\TestCase;

final class SignedTransportTest extends TestCase
{
    private const string PROBLEM = '{"code":"billium.auth.denied","retryable":false,"sameKey":false,"status":403,"title":"Denied"}';

    public function testDecodesAuthenticatedProblem(): void
    {
        $transport = $this->transport(self::PROBLEM);

        try {
            $transport->post('/billium/v1/sellers/seller-a/queries', '{}');
            self::fail('Expected an authenticated problem.');
        } catch (ProblemException $problem) {
            self::assertSame(403, $problem->status);
            self::assertSame('billium.auth.denied', $problem->problemCode);
            self::assertFalse($problem->retryable);
            self::assertFalse($problem->sameKey);
        }
    }

    public function testRejectsTamperedBodyBeforeDecodingProblem(): void
    {
        $transport = $this->transport(str_replace('Denied', 'Tampered', self::PROBLEM));

        $this->expectException(UnexpectedValueException::class);
        $this->expectExceptionMessage('Invalid Billium response signature.');
        $transport->post('/billium/v1/sellers/seller-a/queries', '{}');
    }

    private function transport(string $body): SignedTransport
    {
        $keypair = sodium_crypto_sign_seed_keypair(str_repeat("\x17", SODIUM_CRYPTO_SIGN_SEEDBYTES));
        $signature = sodium_crypto_sign_detached(self::PROBLEM, sodium_crypto_sign_secretkey($keypair));
        $http = new Factory();
        $http->fake([
            'http://billium.test/*' => Factory::response($body, 403, [
                'Content-Type' => 'application/problem+json',
                'X-Axioma-Wire-Signature' => 'ed25519;kid=server;sig='
                    .sodium_bin2base64($signature, SODIUM_BASE64_VARIANT_URLSAFE_NO_PADDING),
            ]),
        ])->preventStrayRequests();

        return new SignedTransport(
            $http,
            'http://billium.test',
            'client',
            str_repeat('0b', SODIUM_CRYPTO_SIGN_SEEDBYTES),
            'server',
            sodium_bin2hex(sodium_crypto_sign_publickey($keypair)),
        );
    }
}
