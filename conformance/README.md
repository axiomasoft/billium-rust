# MoneyWire conformance

The three adapters replay the same upstream JSONL script. The runner checks the source commit and fixture bytes, validates the handshake, compares each output with the source `expect`, and requires a clean exit from every adapter.

| Source commit and scenario | Owner and adaptation | Independent expected | Observed result and evidence |
|---|---|---|---|
| `a3910f4407d253e0277cb75ee8fb3abe20a08654`, `money/bounds/parse-rub-above-2p53`, revision `2027-01` | `billium-core` adapts PHP `Codec::decodeMoney` and `Money::toWire` through `MoneyWire::parse_legacy` and `MoneyWire` serialization. The `billium-conformance` binary exposes `money.parse` and `money.format`. | `90071992547409.93 RUB` parses as minor string `9007199254740993` and formats back to the original amount string. | PHP, Dart and Rust passed both steps. SHA-256 of each output array in compact, key-sorted JSON was `38dcd2e39957d602ef4dcf62ea2ebed799d36368c214a1f8e46f96574887661d`. |

The fixture preserves the source identifiers BC-MW-08, BC-MW-09, BC-MW-10, REQ-ACC-13 and D19. The runner uses the donor's `conformance/runner` session, validators and comparison rules. It extends the ready/config profile enum in memory to admit `rust`.

Run from the Rust workspace with a prepared read-only Billium checkout at the pinned commit. The PHP adapter uses its installed Composer dependencies. The Dart adapter uses its resolved package config. Python needs the upstream runner dependencies `jsonschema` and `referencing`.

```sh
cargo build --locked -p billium-testkit --bin billium-conformance
python3 conformance/money_parity.py --donor "$BILLIUM_DONOR" \
    --rust-adapter "${CARGO_TARGET_DIR:-target}/debug/billium-conformance"
```

Use `--dart /path/to/dart-sdk/bin/dart` to select the standalone VM when the default Dart command is a Flutter wrapper. The scoped Cargo gate also drives the Rust executable against the vendored fixture.
