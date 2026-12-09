# Billium ledger client for Laravel

Install `billium/laravel` from your Composer repository, or use this directory as a Composer path repository. Laravel package discovery registers `Billium\Laravel\LedgerClient` for constructor injection.

Set the following environment variables for the ledger-only host:

| Variable | Value |
|---|---|
| `BILLIUM_ORIGIN` | Origin of the Billium server |
| `BILLIUM_CLIENT_KID` | Ingress key ID provisioned on the server |
| `BILLIUM_CLIENT_SEED` | Ingress Ed25519 seed, 32 bytes encoded as hex |
| `BILLIUM_SERVER_KID` | Response signing key ID |
| `BILLIUM_SERVER_PUBLIC_KEY` | Response Ed25519 public key, 32 bytes encoded as hex |
| `BILLIUM_INSTALLATION_REF`, `BILLIUM_ENVIRONMENT`, `BILLIUM_SELLER_REF` | Scope of the server grant |

Use `PaymentObservation::fromCanonicalJson($bytes)` with the source's complete canonical `payment.observation.v1` envelope. `LedgerClient::observe()` forwards the original bytes and returns an `AllocationReceipt` on HTTP 200 or an `ObservationCustody` on HTTP 202. Use `paymentStatus($paymentRef)` for the payment projection and `findReceipt($receiptRef)` for a stored allocation receipt. The client exposes confirmed money as decimal amount and currency strings. Authenticated RFC 9457 failures surface as `ProblemException`.

## Standalone server smoke

From the repository root, install the bridge's dev dependencies and invoke the ledger server fixture with the Laravel client selected. The fixture runs the workspace migrations on PG 19 and starts the standalone server. The five-second smoke budget starts after the PG fixture has been installed.

```sh
composer --working-dir=bridges/billium-laravel install
BILLIUM_LEDGER_SMOKE_CLIENT=laravel cargo test --locked -p billium-server --test ledger_http -- --nocapture
```
