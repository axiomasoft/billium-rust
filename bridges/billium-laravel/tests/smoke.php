<?php

declare(strict_types=1);

use Billium\Laravel\AllocationReceipt;
use Billium\Laravel\BilliumServiceProvider;
use Billium\Laravel\LedgerClient;
use Billium\Laravel\PaymentObservation;
use Illuminate\Config\Repository;
use Illuminate\Foundation\Application;
use PHPUnit\Framework\Assert;

require dirname(__DIR__).'/vendor/autoload.php';

$host = new Application(dirname(__DIR__));
$host->instance('config', new Repository());
$host->register(BilliumServiceProvider::class);
$client = $host->make(LedgerClient::class);

$fixture = fopen($argv[1] ?? throw new InvalidArgumentException('Missing observation fixture.'), 'r');
if ($fixture === false) {
    throw new RuntimeException('Cannot open observation fixture.');
}
try {
    $line = fgets($fixture);
    if ($line === false) {
        throw new RuntimeException('Observation fixture is empty.');
    }
} finally {
    fclose($fixture);
}

$observation = PaymentObservation::fromCanonicalJson(rtrim($line, "\r\n"));
$receipt = $client->observe($observation);
Assert::assertInstanceOf(AllocationReceipt::class, $receipt);
Assert::assertSame('observation:embedded-commerz:op-1#1', $receipt->receiptRef);
Assert::assertFalse($receipt->replayed);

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
Assert::assertSame($receipt->digest, $found->digest);
Assert::assertSame($receipt->body, $found->body);
fwrite(STDOUT, "Laravel ledger smoke passed\n");
