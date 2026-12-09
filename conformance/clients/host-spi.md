# Signed host SPI

Set `host_spi.payment` and/or `host_spi.rendering` in the standalone server's
`BILLIUM_HOST_CONFIG`. Each endpoint entry specifies `url`, `kid` and
`public_key` (hex Ed25519 public key). The server uses its configured signing
key to authenticate calls. Transport allows HTTPS and loopback HTTP, with a
two-second total timeout. The response is trusted only for its signed request
nonce. Keep old binding IDs and endpoints available while operations drain.

- **Payment.** Set `namespace`, `manage` (defaults to false), `active`, `writer`
  (endpoint), and `drivers` (immutable driver revision keyed to
  `{endpoint, actions}`). Actions use the execution port's snake-case values.
  Register or rotate the qualified merchant through `registerMerchant` with
  `previousRevisionRef` on rotation. The new merchant's `driverRef` must match
  `active` for new reservations. Existing attempts use the original merchant
  in both dispatch and lookup. Keep driver IDs revision-specific.
- **Rendering.** Set `active`, `renderers` (binding ID keyed to
  `{revision, endpoint}`), `storage` (endpoint), and `delivery_channel` (the
  installed relay destination). A `revision` has `name`, `version` and
  `digest`. `requestRender` accepts `legalDocumentRef`, `template` (same
  revision shape), `locale` and optional `renderer`. The first accepted
  request binds the revision. Replays use its persisted selection. Storage
  must accept repeated writes of the same digest under the same scoped blob
  identity and refuse conflicting content.

The [host OpenAPI](../../contracts/openapi/host-operations.json) defines the
signed `execution-commands` and `render-commands` entry points. The existing
`readRender` query resolves storage grants. Payment command inputs are
`RegisterMerchant`, `PaymentIntent`, `ProviderOperation`, `ArchivedCallback`,
and `ReduceCallback` from `billium-execution`. A 503 on dispatch can signal an
unknown provider outcome. Replay the original command and key to resolve it
through lookup.

## Laravel bindings

Enable `billium.spi.enabled` to register `POST /billium/host-spi/v1`. Set
`tenant_ref`, `installation_ref`, `seller_ref`, `environment` and the payment
`namespace` for the granted principal. Set `kid` and `seed` for the Laravel
response signer, and `rust_kid` and `rust_public_key` for the Rust verifier.
Configure `billium.spi.bindings[binding][operation]` with the container class
or alias implementing `Billium\Laravel\Host\Driver`. The driver receives the
exact input object and the stable idempotency key when present.

| Operation | Binding | Input | Result |
| --- | --- | --- | --- |
| `payment.admit` | `writer` | Intent, owner session ref and authority epoch | `WriterLease` |
| `payment.perform`, `payment.find` | Frozen merchant driver | `PaymentAttempt` and attempt ref as idempotency key | `confirmed` or `declined` |
| `payment.verifyCallback` | Frozen merchant driver | Merchant and archived evidence | `VerifiedCharge` |
| `document.render` | Frozen renderer | Request, issued document, approved finalization and profile | `contentType` and unpadded base64url `bytes` |
| `document.store` | `storage` | Blob and unpadded base64url bytes, with blob ref as idempotency key | JSON null |
| `document.readGrant` | `storage` | Blob and UTC expiry | Scoped temporary URL |

The writer attests the qualified merchant and writer lease. Payment drivers
must verify the exact provider effect and use the attempt key for provider
idempotency. Lookup only retrieves evidence. Unknown outcomes return a failure
rather than `declined`. Hosts annotate provider callbacks with a secure archive
ref and verify the original provider signature before returning `VerifiedCharge`.

## Smoke

Run `cargo test --locked -p billium-server --test host_spi -- --nocapture`.
It starts the packaged server against PostgreSQL 19 and rotates both active
bindings while their original work is still pending. The measured smoke starts
after database fixture setup.
