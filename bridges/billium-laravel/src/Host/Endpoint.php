<?php

declare(strict_types=1);

namespace Billium\Laravel\Host;

use Accredify\JsonCanonicalize\JCS;
use Billium\Laravel\Wire\SignatureKeys;
use DateTimeImmutable;
use Illuminate\Contracts\Config\Repository;
use Illuminate\Contracts\Container\Container;
use Illuminate\Http\Request;
use InvalidArgumentException;
use JsonException;
use Symfony\Component\HttpFoundation\Response;
use UnexpectedValueException;

final readonly class Endpoint
{
    public function __construct(private Repository $config, private Container $container) {}

    public function __invoke(Request $request): Response
    {
        $bytes = $request->getContent();
        if (strlen($bytes) > 8 * 1024 * 1024 || !$request->isJson()) {
            return new Response('', 400);
        }
        $keys = new SignatureKeys(
            $this->setting('kid'),
            $this->setting('seed'),
            $this->setting('rust_kid'),
            $this->setting('rust_public_key'),
            'request',
        );
        try {
            $frame = $keys->verify($bytes, $request->headers->all(SignatureKeys::HEADER));
            $frame->expect('schema', 'billium.host.spi.request.v1');
            $nonce = $frame->string('nonce');
            $expiry = $frame->string('expiresAt');
            $input = $frame->object('input');
            $binding = $frame->string('binding');
            $operation = $frame->string('operation');
            $scope = $frame->object('scope');
            $namespace = $frame->optionalString('namespace');
            $idempotencyKey = $frame->optionalString('idempotencyKey');
            $scope->expect('tenantRef', $this->setting('tenant_ref'));
            $scope->expect('installationRef', $this->setting('installation_ref'));
            $scope->expect('sellerRef', $this->setting('seller_ref'));
            $scope->expect('environment', $this->setting('environment'));
            if ($namespace !== null && $namespace !== $this->config->get('billium.spi.namespace')) {
                return new Response('', 403);
            }
        } catch (UnexpectedValueException|JsonException|InvalidArgumentException) {
            return new Response('', 403);
        }
        if (preg_match('/\A[0-9a-f]{32}\z/', $nonce) !== 1
            || preg_match('/\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z\z/', $expiry) !== 1) {
            return new Response('', 400);
        }
        $deadline = DateTimeImmutable::createFromFormat('!Y-m-d\TH:i:s.uP', $expiry);
        $now = new DateTimeImmutable();
        if ($deadline === false || $deadline <= $now || $deadline > $now->modify('+35 seconds')
            || $request->headers->all('Idempotency-Key') !== ($idempotencyKey === null ? [] : [$idempotencyKey])
            || (in_array($operation, ['payment.perform', 'payment.find', 'document.store'], true) && $idempotencyKey === null)) {
            return new Response('', 403);
        }

        $bindings = $this->config->get('billium.spi.bindings');
        $operations = is_array($bindings) ? ($bindings[$binding] ?? null) : null;
        $implementation = is_array($operations) ? ($operations[$operation] ?? null) : null;
        if (!is_string($implementation) || $implementation === '') {
            return new Response('', 404);
        }
        $driver = $this->container->make($implementation);
        if (!$driver instanceof Driver) {
            throw new InvalidArgumentException('Expected a Billium host SPI driver.');
        }
        $reply = json_encode([
            'schema' => 'billium.host.spi.result.v1',
            'nonce' => $nonce,
            'result' => $driver->invoke($operation, $input, $idempotencyKey),
        ], JSON_THROW_ON_ERROR);
        $canonical = (new JCS)->canonicalize($reply);

        return new Response($canonical, 200, [
            'Content-Type' => 'application/json',
            'Cache-Control' => 'no-store',
            SignatureKeys::HEADER => $keys->sign($canonical),
        ]);
    }

    private function setting(string $key): string
    {
        $value = $this->config->get('billium.spi.'.$key);
        if (!is_string($value) || $value === '') {
            throw new InvalidArgumentException("Missing Billium SPI configuration {$key}.");
        }

        return $value;
    }
}
