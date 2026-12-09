<?php

declare(strict_types=1);

use Billium\Laravel\BilliumServiceProvider;
use Billium\Laravel\Host\Driver;
use Billium\Laravel\Wire\JsonObject;
use Billium\Laravel\Wire\SignatureKeys;
use Illuminate\Config\Repository;
use Illuminate\Foundation\Application;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Request;
use Illuminate\Routing\Router;

require __DIR__.'/vendor/autoload.php';

$request = Request::capture();
$app = new Application(__DIR__);
$app->instance('request', $request);
$config = new Repository();
$app->instance('config', $config);
$app->register(BilliumServiceProvider::class);
$config->set('billium.spi.enabled', true);
$config->set('billium.spi.bindings', ['v1' => ['payment.find' => Driver::class]]);
$app->instance(Driver::class, new class($request) implements Driver {
    public function __construct(private Request $request) {}

    public function invoke(string $operation, JsonObject $input, ?string $idempotencyKey): string
    {
        if ($operation !== 'payment.find' || $input->string('attemptRef') !== $idempotencyKey) {
            throw new RuntimeException('Unexpected recovery operation or key.');
        }
        // The loopback provider fixture owns the durable call transcript for this rehearsal.
        $reply = (new Factory())->withHeaders([
            SignatureKeys::HEADER => $this->request->header(SignatureKeys::HEADER),
            'Idempotency-Key' => $idempotencyKey,
        ])->withBody($this->request->getContent(), 'application/json')->post(getenv('BILLIUM_FIXTURE_PROVIDER'));
        return $reply->throw()->json('result');
    }
});
$app->boot();
$app->make(Router::class)->dispatch($request)->send();
