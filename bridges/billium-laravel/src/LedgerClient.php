<?php

declare(strict_types=1);

namespace Billium\Laravel;

use Accredify\JsonCanonicalize\JCS;
use Billium\Laravel\Wire\JsonObject;
use Billium\Laravel\Wire\SignedTransport;
use InvalidArgumentException;
use UnexpectedValueException;

final readonly class LedgerClient
{
    public function __construct(
        private SignedTransport $transport,
        private string $installationRef,
        private string $environment,
        private string $sellerRef,
    ) {}

    public function observe(PaymentObservation $observation): AllocationReceipt|ObservationCustody
    {
        if ($observation->installationRef !== $this->installationRef
            || $observation->environment !== $this->environment
            || $observation->sellerRef !== $this->sellerRef) {
            throw new InvalidArgumentException('Observation scope differs from the configured Billium scope.');
        }
        [$status, $body] = $this->post('observations', $observation->bytes);

        return match ($status) {
            200 => AllocationReceipt::decode($this->expectSchema($body, 'ledger.allocation_receipt.v1')),
            202 => ObservationCustody::decode($this->expectSchema($body, 'ledger.observation_custody.v1')),
            default => throw new UnexpectedValueException('Unexpected Billium observation HTTP status.'),
        };
    }

    public function paymentStatus(string $paymentRef, ?string $sourceAuthority = null): PaymentStatus
    {
        $selector = ['paymentRef' => $paymentRef];
        if ($sourceAuthority !== null) {
            $selector['sourceAuthority'] = $sourceAuthority;
        }
        $body = $this->request('queries', 'billium.query.v1', [
            'query' => 'paymentStatus',
            'selector' => $selector,
        ], 'ledger.payment_status.v1');
        $result = $body->object('result');
        $result->expect('paymentRef', $paymentRef);
        if ($sourceAuthority !== null) {
            $result->expect('sourceAuthority', $sourceAuthority);
        }

        return PaymentStatus::decode($result);
    }

    public function findReceipt(string $receiptRef): AllocationReceipt
    {
        $body = $this->request('receipts/find', 'receipt.find.v1', ['receiptRef' => $receiptRef], 'receipt.find.v1');
        $body->expect('receiptRef', $receiptRef);
        $body->expect('status', 'found');
        $body->expect('receiptSchema', 'ledger.allocation_receipt.v1');
        $receipt = $body->object('body');
        $this->checkScope($receipt);
        $receipt->expect('receiptRef', $receiptRef);

        return AllocationReceipt::decode($this->expectSchema($receipt, 'ledger.allocation_receipt.v1'));
    }

    public function issueInvoiceDocument(string $commandKey, IssueInvoiceDocument $issue): IssuedInvoiceReceipt
    {
        $body = $this->request('legal-document-commands', 'documents.legal.command.v1', [
            'commandKey' => $commandKey,
            'command' => ['operation' => 'issueInvoiceDocument', 'input' => $issue->fields()],
        ], 'billium.host.receipt.v1', $commandKey);
        $body->expect('receiptClass', 'documents.legal_document.issued');
        $document = $body->object('result');
        $document->expect('documentType', 'invoice');
        $document->expect('legalDocumentRef', $issue->legalDocumentRef);
        $document->expect('economicRef', $issue->invoiceRef);

        return new IssuedInvoiceReceipt(
            $body->string('receiptRef'),
            $body->boolean('replayed'),
            LegalDocument::decode($document),
        );
    }

    public function readLegalDocument(string $legalDocumentRef): LegalDocument
    {
        $body = $this->request('legal-document-queries', 'documents.legal.query.v1', [
            'query' => ['operation' => 'readLegalDocument', 'input' => $legalDocumentRef],
        ], 'documents.legal.result.v1');
        $document = $body->object('result');
        $document->expect('legalDocumentRef', $legalDocumentRef);

        return LegalDocument::decode($document);
    }

    /** @param array<string, mixed> $fields */
    private function request(
        string $action,
        string $schema,
        array $fields,
        string $responseSchema,
        ?string $commandKey = null,
    ): JsonObject {
        $bytes = (new JCS)->canonicalizeValue([
            'schema' => $schema,
            'installationRef' => $this->installationRef,
            'environment' => $this->environment,
            'sellerRef' => $this->sellerRef,
            ...$fields,
        ]);
        try {
            [$status, $body] = $this->post($action, $bytes, $commandKey);
        } catch (ProblemException $problem) {
            if (!$problem->retryable || ($commandKey !== null && !$problem->sameKey)) {
                throw $problem;
            }
            usleep(100_000);
            [$status, $body] = $this->post($action, $bytes, $commandKey);
        }
        if ($status !== 200) {
            throw new UnexpectedValueException('Unexpected Billium HTTP status.');
        }

        return $this->expectSchema($body, $responseSchema);
    }

    /** @return array{int, JsonObject} */
    private function post(string $action, string $bytes, ?string $commandKey = null): array
    {
        [$status, $body] = $this->transport->post(
            '/billium/v1/sellers/'.rawurlencode($this->sellerRef).'/'.$action,
            $bytes,
            $commandKey,
        );
        $this->checkScope($body);

        return [$status, $body];
    }

    private function checkScope(JsonObject $body): void
    {
        $body->expect('installationRef', $this->installationRef);
        $body->expect('environment', $this->environment);
        $body->expect('sellerRef', $this->sellerRef);
    }

    private function expectSchema(JsonObject $body, string $schema): JsonObject
    {
        $body->expect('schema', $schema);

        return $body;
    }
}
