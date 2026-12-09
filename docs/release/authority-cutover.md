# Authority cutover and release evidence

PASS-1 rehearses a writer handoff on a single Billium PostgreSQL 19 installation. Use a dedicated canary installation for the selected seller and environment. Financial admission is installation-wide, so all writers for that installation are affected. The existing receipt namespace stays in place. The PG session fence covers admitted financial roots. Disable commercial catalog mutators and all other independently admitted paths during the handoff. The history importer at the base SHA stores an archive and reconciliation receipts. Cross-installation PHP state adoption and routing and provider retirement need separate evidence from their owners.

## Operator entry point

Apply the platform migration with the migration owner. Provision a separate operator login named `billium_cutover` with `NOSUPERUSER NOBYPASSRLS` and grant its permissions using `psql -v ON_ERROR_STOP=1 -v schema=your_schema -f deploy/authority-cutover-grants.sql`. Keep the credentials on the operator host. The server continues to use its regular `billium_app` connection.

Use `BILLIUM_CUTOVER_CONFIG` to point to a JSON file with `schema`, `scope` (`tenant`, `installation`, `seller`, `environment`), `source_kid`, `source_key`, `authority_kid`, and `authority_key`. The two Ed25519 public keys are hex strings. Set `BILLIUM_CUTOVER_DATABASE_URL_FILE` to the operator credential file.

1. Pause ingress, workers, scheduled jobs and external egress for the installation. Save the frozen snapshot and tail, live retention evidence, reconciliation and the recovery plan outside the restored ledger. The plan's `evidenceDigest` references the canonical evidence bundle. Its `schema` is `billium.authority.cutover.v1`. Its `scope` matches the operator grant. Its `source` and `target` each supply `id` (financial-session ULID), `ownerSessionRef`, `deploymentGeneration`, `attachmentGeneration`, `authorityEpoch` and `epoch`. Encode all four counters as positive decimal strings. The target advances both epochs by one.
2. Run `billium-server --authority-cutover seal.json`. The packet carries `plan` and `freeze`. Each proof wraps a `document` and a `signature` in the existing Ed25519 wire-header format. Sign the JCS document `{"kind":"sourceFreezeCertificate","planDigest":"sha256:…","expiresAt":"…Z"}` with the source key. The command waits for admitted financial transactions through the PG session row lock and leaves a sealed source. Save the canonical receipt.
3. Verify that source admission stayed closed, its session was retired, and the evidence and retention still apply. Add an `activation` object to the same packet with `retirement` and `certificate`. Their proof documents use `retirementProof` and `activationCertificate` as `kind`, respectively. Sign retirement with the source key and activation with the deployment authority key. Keep the same plan digest and a live expiry on each proof. Run `billium-server --authority-cutover activate.json`. Save the receipt. Configure the target process for the new session and use its returned `certificateDigest` as the host configuration's `certificate`.
4. Replay the earlier key and compare the stored receipt ID and result, then send the next command. Keep the old worker fenced and record the two local commit epochs. The PG 19 rehearsal runs with `cargo test --locked -p billium-server --test authority_cutover`. Its measured smoke starts after fixture provisioning and runs through the production CLI and signed HTTP endpoints.

Before the target writes, preserve proof of the absence of target effects before commissioning a new source epoch. After a target write, save the cutover receipts, accepted command receipts, tail and reconciliation report. Recover forward or complete a reverse handoff with the new facts and a fresh authority epoch. The full payment and refund cycle, daily reconciliation and reverse handoff are PASS-2 evidence.

## Package an approved candidate

Run from the clean candidate with the release toolchain. Supply a digest-pinned Debian-compatible runtime base, an empty output directory outside the checkout and the approved Ed25519 release key. Retain the output from both independent reviewers for the same candidate SHA before publication.

```sh
cargo build --locked --release -p billium-server --features remote
install -m 0555 "${CARGO_TARGET_DIR:-target}/release/billium-server" "$RELEASE_OUT/billium-server"
git rev-parse HEAD > "$RELEASE_OUT/candidate.git"
docker buildx build --file deploy/Containerfile --build-arg "RUNTIME_BASE=$RUNTIME_BASE" \
    --output "type=oci,dest=$RELEASE_OUT/billium-server.oci.tar" "$RELEASE_OUT"
composer --working-dir=bridges/billium-laravel archive --format=zip \
    --dir="$RELEASE_OUT" --file=billium-laravel
syft scan "oci-archive:$RELEASE_OUT/billium-server.oci.tar" -o "cyclonedx-json=$RELEASE_OUT/runtime.sbom.json"
syft scan dir:bridges/billium-laravel -o "cyclonedx-json=$RELEASE_OUT/composer.sbom.json"
syft scan dir:. -o "cyclonedx-json=$RELEASE_OUT/source.sbom.json"
```

Save the rehearsal and rollback evidence as `cutover-evidence.json` in the output directory with the source, candidate, scope, signed proof references, old and new receipts and observed epoch results. Save the previous signed package reference and the recovery decision there. Run the signing commands from the output directory.

```sh
sha256sum candidate.git billium-server billium-server.oci.tar billium-laravel.zip \
    runtime.sbom.json composer.sbom.json source.sbom.json cutover-evidence.json > SHA256SUMS
openssl pkeyutl -sign -rawin -inkey "$RELEASE_SIGNING_KEY" -in SHA256SUMS -out SHA256SUMS.sig
openssl pkeyutl -verify -rawin -pubin -inkey "$RELEASE_PUBLIC_KEY" -in SHA256SUMS -sigfile SHA256SUMS.sig
sha256sum -c SHA256SUMS
```
