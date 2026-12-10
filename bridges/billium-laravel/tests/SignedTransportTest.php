<?php

declare(strict_types=1);

use Billium\Laravel\IssueInvoiceDocument;
use Billium\Laravel\LedgerClient;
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

    public function testRetriesAnAuthenticatedSameKeyProblemWithTheOriginalSignedCommand(): void
    {
        $http = new Factory();
        $retry = '{"code":"billium.lookup.unavailable","retryable":true,"sameKey":true,"status":503,"title":"Unavailable"}';
        $http->fakeSequence()
            ->push($retry, 503, $this->signedProblemHeaders($retry))
            ->push(self::PROBLEM, 403, $this->signedProblemHeaders(self::PROBLEM));
        $client = new LedgerClient($this->signedTransport($http), 'inst', 'test', 'seller-a');
        $issue = new IssueInvoiceDocument('doc', '1', 'fin', 'digest', 'ser', '2026', 'account', 'invoice');

        try {
            $client->issueInvoiceDocument('issue-1', $issue);
            self::fail('Expected the terminal problem.');
        } catch (ProblemException $problem) {
            self::assertSame(403, $problem->status);
        }

        $http->assertSentCount(2);
        $first = $http->recorded()[0][0];
        $second = $http->recorded()[1][0];
        self::assertSame(['issue-1'], $first->header('Idempotency-Key'));
        self::assertSame($first->header('Idempotency-Key'), $second->header('Idempotency-Key'));
        self::assertSame($first->header('X-Axioma-Wire-Signature'), $second->header('X-Axioma-Wire-Signature'));
        self::assertSame($first->body(), $second->body());
    }

    public function testRejectsPlainHttpOriginOutsideLoopback(): void
    {
        $this->expectException(InvalidArgumentException::class);
        $this->signedTransport(new Factory(), 'http://billium.test');
    }

    public function testAcceptsPlainHttpOriginOnLoopback(): void
    {
        foreach (['http://127.0.0.1:8080', 'http://localhost', 'http://[::1]:8080'] as $origin) {
            self::assertInstanceOf(SignedTransport::class, $this->signedTransport(new Factory(), $origin));
        }
    }

    private function transport(string $body): SignedTransport
    {
        $http = new Factory();
        $http->fake([
            'https://billium.test/*' => Factory::response($body, 403, $this->signedProblemHeaders(self::PROBLEM)),
        ])->preventStrayRequests();

        return $this->signedTransport($http);
    }

    /** @return array<string, string> */
    private function signedProblemHeaders(string $body): array
    {
        $signature = sodium_crypto_sign_detached($body, sodium_crypto_sign_secretkey($this->keypair()));

        return [
            'Content-Type' => 'application/problem+json',
            'X-Axioma-Wire-Signature' => 'ed25519;kid=server;sig='
                .sodium_bin2base64($signature, SODIUM_BASE64_VARIANT_URLSAFE_NO_PADDING),
        ];
    }

    private function signedTransport(Factory $http, string $origin = 'https://billium.test'): SignedTransport
    {
        return new SignedTransport(
            $http,
            $origin,
            'client',
            str_repeat('0b', SODIUM_CRYPTO_SIGN_SEEDBYTES),
            'server',
            sodium_bin2hex(sodium_crypto_sign_publickey($this->keypair())),
        );
    }

    /** @return non-empty-string */
    private function keypair(): string
    {
        return sodium_crypto_sign_seed_keypair(str_repeat("\x17", SODIUM_CRYPTO_SIGN_SEEDBYTES));
    }
}
