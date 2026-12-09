<?php

declare(strict_types=1);

use Billium\Laravel\AllocationReceipt;
use Billium\Laravel\BilliumServiceProvider;
use Billium\Laravel\LedgerClient;
use Billium\Laravel\PaymentObservation;
use Billium\Laravel\ObservationCustody;
use Illuminate\Config\Repository;
use Illuminate\Foundation\Application;
use PHPUnit\Framework\Assert;

require dirname(__DIR__).'/vendor/autoload.php';

$host = new Application(dirname(__DIR__));
$host->instance('config', new Repository());
$host->register(BilliumServiceProvider::class);
$http = $host->make(Illuminate\Http\Client\Factory::class);
$host->instance(Illuminate\Http\Client\Factory::class, $http);
if (getenv('BILLIUM_DROP_RESPONSE') === '1') {
    require dirname(__DIR__, 3).'/conformance/clients/laravel/drop-response.php';
    dropCommittedResponse($http, 'ledger.allocation_receipt.v1');
}
$client = $host->make(LedgerClient::class);

$fixture = fopen($argv[1] ?? throw new InvalidArgumentException('Missing observation fixture.'), 'r');
if ($fixture === false) {
    throw new RuntimeException('Cannot open observation fixture.');
}
try {
    $line = fgets($fixture);
    $gap = fgets($fixture);
    if ($line === false || $gap === false) {
        throw new RuntimeException('Observation fixture is empty.');
    }
} finally {
    fclose($fixture);
}

$observation = PaymentObservation::fromCanonicalJson(rtrim($line, "\r\n"));
$receipt = $client->observe($observation);
Assert::assertInstanceOf(AllocationReceipt::class, $receipt);
Assert::assertSame('observation:embedded-commerz:op-1#1', $receipt->receiptRef);
$replay = in_array($argv[2] ?? '', ['replay', 'recover'], true);
Assert::assertSame($replay, $receipt->replayed);

$status = $client->paymentStatus($observation->operationRef, 'embedded-commerz');
Assert::assertSame('op-1', $status->paymentRef);
Assert::assertNotNull($status->applied);
Assert::assertSame(1, $status->applied->revision);
foreach ([
    [$status->applied->requested, '100.00'],
    [$status->applied->authorizedTotal, '100.00'],
    [$status->applied->capturedTotal, '10.00'],
    [$status->applied->refundedTotal, '0.00'],
] as [$money, $expected]) {
    Assert::assertSame([$expected, 'RUB'], [$money->amount, $money->currency]);
}

$found = $client->findReceipt($receipt->receiptRef);
if (!$replay) {
    Assert::assertSame($receipt->digest, $found->digest);
}
if (($argv[2] ?? '') !== 'replay') {
    $custody = $client->observe(PaymentObservation::fromCanonicalJson(rtrim($gap, "\r\n")));
    Assert::assertInstanceOf(ObservationCustody::class, $custody);
    Assert::assertSame('parked_gap', $custody->status);
    Assert::assertSame('billium.observation.parked', $custody->code);
}
Assert::assertSame($receipt->body, $found->body);
fwrite(STDOUT, "Laravel ledger smoke passed\n");
