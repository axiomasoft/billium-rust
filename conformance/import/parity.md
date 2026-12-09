| Source at PHP Billium a3910f4 | Rust PASS-1 check |
|---|---|
| `ledger/conservation/idempotent-replay-same-receipt` (BC-ID-05/06/07) and `fixtures/integration/import/schema/valid-invoice-history.json` | `history_import` seals a single seller snapshot and overlapping tail. The recovery command retains receipt `allocation:a1`, RUB 2000 minor and `HIST-2026-003001`. Identical replay returns the original receipt with five historical rows, one archive and one publication. |

The combined fixture uses local legacy bigint keys. Its expected archive digest is pinned independently of the Rust exporter. Source table names come from the pinned module ownership manifest. Tail positions and source tokens remain in the signed archive for slice b.
