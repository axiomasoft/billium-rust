# Billium bridge for Laravel

Install `billium/laravel` from your Composer repository, or use this directory as a Composer path repository. Laravel package discovery registers `Billium\Laravel\LedgerClient` for constructor injection.

| PHP | Supported Laravel | PHP extensions |
|---|---|---|
| 8.4.x | 13.x (`^13.0`) | sodium and Laravel's runtime requirements |
| 8.5.x | 13.x (`^13.0`) | sodium and Laravel's runtime requirements |
| 8.6.x | 13.x (`^13.0`) | sodium and Laravel's runtime requirements |

Composer enforces PHP `>=8.4 <8.7` and Illuminate HTTP and Support `^13.0`. The clean-host fixture pins Laravel 13.46.0 and uses PHP 8.4 as its Composer resolution platform.

Set the following environment variables for the Rust server connection.

| Variable | Value |
|---|---|
| `BILLIUM_ORIGIN` | Origin of the Billium server |
| `BILLIUM_CLIENT_KID` | Ingress key ID provisioned on the server |
| `BILLIUM_CLIENT_SEED` | Ingress Ed25519 seed, 32 bytes encoded as hex |
| `BILLIUM_SERVER_KID` | Response signing key ID |
| `BILLIUM_SERVER_PUBLIC_KEY` | Response Ed25519 public key, 32 bytes encoded as hex |
| `BILLIUM_INSTALLATION_REF`, `BILLIUM_ENVIRONMENT`, `BILLIUM_SELLER_REF` | Scope of the server grant |

Use `PaymentObservation::fromCanonicalJson($bytes)` with the source's complete canonical `payment.observation.v1` envelope. `LedgerClient::observe()` forwards the original bytes and returns an `AllocationReceipt` on HTTP 200 or an `ObservationCustody` on HTTP 202. Use `paymentStatus($paymentRef)` for the payment projection and `findReceipt($receiptRef)` for a stored allocation receipt. The client exposes confirmed money as decimal amount and currency strings. Authenticated RFC 9457 failures surface as `ProblemException`.

## Legal invoice issuance

Enable the documents grant on the Rust listener and provision its adopted financial session. Prepare the draft invoice, registered series and approved finalization through the host operations. Carry the returned `approvedSnapshotDigest` into `IssueInvoiceDocument`. The Laravel client sends the issue command to the Rust server, which numbers the document and issues the ledger invoice in one transaction. [Host operation and migration map](../../conformance/clients/host-operations.md)

`LedgerClient::issueInvoiceDocument($commandKey, $issue)` returns an `IssuedInvoiceReceipt` with the receipt reference, replay flag and issued document. Use a stable 1–200 character key with visible ASCII characters. The signed body key and `Idempotency-Key` header carry the same value. Use `readLegalDocument($legalDocumentRef)` to recover an issued document after an uncertain response. The scoped lookup returns HTTP 403 for an unknown or inaccessible document. Verify the configured grant and keep the original scope, key and input when recovering the command by replay. Amounts in these document results are exact minor-unit strings with a currency.

Reads retry a verified `retryable` problem once after 100 ms. Issuance also requires `sameKey: true` and reuses the original body and key. Connection failures surface to the caller for lookup or replay with the original identity.

From the repository root, install the clean application and run the smoke against the standalone Rust server on PostgreSQL 19. The five-second timer covers server startup, Laravel boot, draft preparation, issuance, lookup and replay after database setup and Composer installation.

```sh
composer --working-dir=conformance/clients/laravel update --no-interaction
cargo test --locked -p billium-server --test laravel_documents -- --ignored --nocapture
```

To refresh an existing fixture after bridge source changes, run `composer --working-dir=conformance/clients/laravel reinstall billium/laravel`.

## Standalone server smoke

From the repository root, install the bridge's dev dependencies and invoke the ledger server fixture with the Laravel client selected. The fixture runs the workspace migrations on PG 19 and starts the standalone server. The five-second smoke budget starts after the PG fixture has been installed.

```sh
composer --working-dir=bridges/billium-laravel install
BILLIUM_LEDGER_SMOKE_CLIENT=laravel cargo test --locked -p billium-server --test ledger_http -- --nocapture
```
