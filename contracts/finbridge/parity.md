| Source | Producer entry point | Parity check |
|---|---|---|
| Billium `a3910f4407d253e0277cb75ee8fb3abe20a08654`, `specs/versions/0.3.0/examples/accounting/fact_v1_examples.json` | `FactProjector::project` | All ten signed-body candidates reproduce the donor envelope bytes in JCS and pass the pinned producer and consumer schemas. |
| AiFina `2ca8d48e6f381d176d787434b6ed3edcdf595d76`, S03.02 §2.2 and `JCS-FINBRIDGE-SOURCE-FACT-REF-009` | `FactProjector::project` | Invoice identity, unsigned envelope JCS, transport digest and normalized economic hash match vector 009. |
