<?php

declare(strict_types=1);

use Accredify\JsonCanonicalize\JCS;
use Billium\Laravel\BilliumServiceProvider;
use Billium\Laravel\IssueInvoiceDocument;
use Billium\Laravel\LedgerClient;
use Billium\Laravel\ProblemException;
use Billium\Laravel\Wire\JsonObject;
use Billium\Laravel\Wire\SignedTransport;
use Composer\InstalledVersions;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Foundation\Application;

require __DIR__.'/vendor/autoload.php';
require __DIR__.'/drop-response.php';

function verify(bool $condition, string $message): void
{
    if (!$condition) {
        throw new RuntimeException($message);
    }
}

$packages = array_values(array_filter(
    InstalledVersions::getInstalledPackages(),
    static fn (string $name): bool => str_starts_with($name, 'billium/'),
));
sort($packages);
verify($packages === ['billium/conformance-laravel', 'billium/laravel'], 'Unexpected Billium package footprint.');

$app = Application::configure(__DIR__)->withExceptions()->create();
$app->useBootstrapPath($argv[1]);
$app->useStoragePath($argv[1].'/storage');
$app->make(Kernel::class)->bootstrap();
verify(count($app->getProviders(BilliumServiceProvider::class)) === 1, 'Composer did not discover the bridge.');
$http = $app->make(Illuminate\Http\Client\Factory::class);
$app->instance(Illuminate\Http\Client\Factory::class, $http);
$client = $app->make(LedgerClient::class);
$transport = $app->make(SignedTransport::class);

// Host-supplied preparation data from DocumentsCharacterizationTest at a3910f4.
// The signed Rust commands create the draft and approve the frozen basis.
$prepare = static function (string $lane, string $operation, array $input) use ($transport): JsonObject {
    [$path, $schema] = match ($lane) {
        'ledger' => ['receivable-commands', 'ledger.receivable.command.v1'],
        'documents' => ['legal-document-commands', 'documents.legal.command.v1'],
    };
    [$status, $receipt] = $transport->post(
        '/billium/v1/sellers/seller-a/'.$path,
        (new JCS)->canonicalizeValue([
            'schema' => $schema,
            'installationRef' => 'inst-test',
            'environment' => 'test',
            'sellerRef' => 'seller-a',
            'commandKey' => $operation,
            'command' => ['operation' => $operation, 'input' => $input],
        ]),
        $operation,
    );
    verify($status === 200, "Preparation failed for {$operation}.");
    $receipt->expect('schema', 'billium.host.receipt.v1');

    return $receipt->object('result');
};

$digest = 'sha256:'.str_repeat('a', 64);
$account = 'account-1';
$invoice = 'inv-char-issue';
$obligation = 'obl_01J00000000000000000000001';
$profile = 'dpr_01J00000000000000000000001';
$series = 'ser_01J00000000000000000000001';
$finalization = 'fin_01J00000000000000000000001';
$documentRef = 'doc_01J00000000000000000000001';

$prepare('ledger', 'recordObligation', [
    'billingAccountRef' => $account, 'obligationRef' => $obligation, 'basisRef' => 'basis-char-issue',
    'customerRef' => 'buyer-1', 'componentRef' => 'item', 'termsDigest' => $digest,
    'money' => ['minor' => '12000', 'currency' => 'RUB'],
]);
$prepare('ledger', 'createInvoice', [
    'billingAccountRef' => $account, 'invoiceRef' => $invoice, 'customerRef' => 'buyer-1',
    'lines' => [['obligationRef' => $obligation, 'taxMinor' => '2000']],
]);
$prepare('documents', 'registerProfile', [
    'profileRef' => $profile, 'version' => '1', 'legalEntityRevision' => '1',
    'supportedTypes' => ['invoice'], 'sellerSnapshot' => ['legalName' => 'Seller'],
]);
$prepare('documents', 'createSeries', [
    'seriesRef' => $series, 'documentType' => 'invoice', 'periodKey' => '2026', 'periodPolicy' => 'yearly',
    'timezone' => 'Europe/Moscow', 'prefix' => 'INV', 'padding' => 6, 'legalEntityRevision' => '1',
]);
$approval = $prepare('documents', 'approveFinalization', [
    'finalizationRef' => $finalization, 'documentType' => 'invoice', 'economicRef' => $invoice,
    'basisRevision' => '1', 'basisDigest' => $digest, 'profileRef' => $profile, 'profileVersion' => '1',
    'buyerSnapshot' => ['legalName' => 'Buyer'], 'termsSnapshot' => ['payment' => 'immediate'],
    'taxSnapshot' => ['evidenceRef' => 'approved-tax'], 'roundingMode' => 'HALF_UP',
    'lines' => [[
        'obligationRef' => $obligation,
        'net' => ['minor' => '10000', 'currency' => 'RUB'],
        'tax' => ['minor' => '2000', 'currency' => 'RUB'],
    ]],
]);

$approvedDigest = $approval->string('approvedSnapshotDigest');
$issue = new IssueInvoiceDocument($documentRef, '1', $finalization, $approvedDigest, $series, '2026', $account, $invoice, 1);
if (getenv('BILLIUM_DROP_RESPONSE') === '1') {
    dropCommittedResponse($http, 'billium.host.receipt.v1');
}
$receipt = $client->issueInvoiceDocument('cmd-char-issue-1', $issue);
$document = $receipt->document;
verify($receipt->replayed === (($argv[2] ?? '') === 'replay'), 'Unexpected replay disposition.');
verify($document->legalNumber === 'INV-2026-000001' && $document->sequenceNumber === '1', 'Unexpected legal number.');
verify($document->approvedSnapshotDigest === $approvedDigest, 'Issuance lost the approved basis.');
verify($document->subtotal->minor === '10000' && $document->subtotal->currency === 'RUB', 'Unexpected subtotal.');
verify($document->tax->minor === '2000' && $document->tax->currency === 'RUB', 'Unexpected tax.');
verify($document->total->minor === '12000' && $document->total->currency === 'RUB', 'Unexpected total.');
verify($client->readLegalDocument($documentRef) == $document, 'Persisted document differs from the issue result.');

$replayed = $client->issueInvoiceDocument('cmd-char-issue-1', $issue);
verify($replayed->replayed && $replayed->receiptRef === $receipt->receiptRef, 'Retry changed the command receipt.');
verify($replayed->document == $document, 'Retry changed the issued document.');
try {
    $client->readLegalDocument('doc_01J00000000000000000000002');
    throw new RuntimeException('An unknown document resolved.');
} catch (ProblemException $problem) {
    verify($problem->status === 403 && $problem->problemCode === 'billium.auth.denied', 'Unexpected lookup problem.');
}
try {
    $transport->post('/billium/v1/sellers/seller-b/legal-document-queries', (new JCS)->canonicalizeValue([
        'schema' => 'documents.legal.query.v1', 'installationRef' => 'inst-test', 'environment' => 'test',
        'sellerRef' => 'seller-b', 'query' => ['operation' => 'readLegalDocument', 'input' => $documentRef],
    ]));
    throw new RuntimeException('A foreign seller resolved the issued document.');
} catch (ProblemException $problem) {
    verify($problem->status === 403 && $problem->problemCode === 'billium.auth.denied', 'Wrong foreign-seller problem.');
}
fwrite(STDOUT, $receipt->receiptRef."\n");
