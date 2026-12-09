| Source at PHP Billium a3910f4 | Rust PASS-1 check |
|---|---|
| `ledger/conservation/idempotent-replay-same-receipt` (BC-ID-05/06/07) and `fixtures/integration/import/schema/valid-invoice-history.json` | `history_import` seals a single seller snapshot and overlapping tail. The recovery command retains receipt `allocation:a1`, RUB 2000 minor and `HIST-2026-003001`. Identical replay returns the original receipt with five historical rows, one archive and one publication. |

The combined fixture uses local legacy bigint keys. Its expected archive digest is pinned independently of the Rust exporter. Source table names come from the pinned module ownership manifest. Tail positions and source tokens remain in the signed archive for slice b.

| Source at PHP Billium a3910f4 | Frozen-tail recovery |
|---|---|
| IM-04, IM-11, IM-14, IM-16; platform migration 100002 and documents migration 600002 | `history_recovery` runs the signed preview, apply, resume and reconcile operations through the server. The tail overlaps the snapshot, updates an obligation and adds EUR history. The report preserves the source series counter, counts pending and delivered destinations separately, and advances to the signed through-cursor beyond the last event. |

The opt-in route is `POST /billium/v1/sellers/{sellerRef}/history`. Set `history_import` in the host config with `source_installation`, `source_book`, and separate `operator` and `source` public keys (each with `kid` and hex `public_key`). The operator signs the scoped operation. Preview and apply also require the source signature over the archive. Resume uses the stored archive selected by batch and preview digest. Reconcile returns the immutable completion report.

The golden in `frozen-tail.json` extends the slice-a archive. Each digest hashes the canonical array of latest [source key, source columns] pairs sorted by table and source ID. Currency groups use the same ordering. Counts and minor totals are historical, grouped by source table. Recovery keeps original undelivered payloads and delivery identities in custody. The live outbox receives the snapshot and tail completion notices only.
