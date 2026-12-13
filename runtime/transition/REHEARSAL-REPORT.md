# M12.1 Topics rehearsal and M12.3 readiness

**Hold the switch.** The September 9, 2026 Estuary copy contains 220 Topic
arguments and 289 comments. All 509 lack the explicit source labels required by
LIFE-34. The current space ACL document is absent too. The transition committed
zero production entities. LIFE-35 has **no production parity result** for the
owner, member or outsider. The populated target measurements below use a
separate synthetic workload.

## Full source scan

The [local runner](README.md#measure-one-topics-snapshot-locally) ran with
`--full --json` on December 13, 2026 on macOS arm64 with Deno 2.9.8 and locked
release binaries. The gzip input was 551,561,160 bytes. Streaming it into a
private 6,799,196,160-byte SQLite copy took 14,027.23 ms. The inspector opened
only the copy with `mode=ro&immutable=1`.

| Engine-v3 table |    Rows |
| --------------- | ------: |
| `branch`        |       1 |
| `commit`        | 507,230 |
| `revision`      | 683,689 |
| `snapshot`      |     844 |
| `head`          | 159,813 |

The empty tables were `authorization`, `invocation`, `blob_store`,
`execution_lease`, `scheduler_basis`, `execution_outbox`, `op_field_epoch`,
`op_submission`, `op_integrated` and `op_checkpoint`.

The reader reconstructed **159,813 of 159,813** scoped heads across 127,611
distinct entity IDs using the memory reader's Fabric JSON decoder and patch
replay. The heads comprise 114,068 sets and 45,745 patches. The tool excluded
523,876 historical revisions. There were no tombstones or decode failures. The
first classification pass took 12,011.56 ms (13,304.94 scoped heads/s).

The physical inventory comprises 35,004 session heads, 5,358 other unsupported
scopes, 119,231 unclassified documents and 220 Topic results excluded as views.
Four pattern and schema pairs identify those results. The logical inventory
below follows each result's argument link and the declared comments list. There
are 288 whole-cell comment links and one inline comment. The rows below overlap
the physical inventory. The December board JSON has a different capture date and
supplies only schema context.

| Logical kind | Carried | Skipped | Unmapped labels | Incompatible | Refused |
| ------------ | ------: | ------: | --------------: | -----------: | ------: |
| Topics       |       0 |     220 |             220 |            0 |       0 |
| Comments     |       0 |     289 |             289 |            0 |       0 |

Missing labels account for every unmapped label. The inline comment shares its
argument's label status. Although 5,237 scoped documents have CFC metadata, none
provides a label on these source values. No parent link was missing. The
incompatibility check covers text field shapes. No real arguments were submitted
for handler validation.

The real transition took 32,866.86 ms including copy hashing, a second source
read and viewer sessions. Writer setup and processing skipped rows took 96.40
ms. Real write throughput is unmeasured. The empty target used 434,176 bytes for
SQLite and 434,184 bytes including ingress. Cold and warm 50-row requests
returned zero rows in 9.64 and 3.94 ms. The entire runner including the
synthetic probe took 56,234.78 ms with cached builds.

## Separate signed workload

A private fixture uses generated text with the observed UTF-16 lengths, blank
and trimming classes and thread sizes. It has its own explicit public labels,
ACL, signed identity bindings and database. A fresh transition principal called
the rewritten board's ordinary `file` and `comment` handlers over loopback. The
entry exports the fields used for comparison.

The native server admits 100 events per principal and instance per second. An
initial run stopped at 100 committed topics, with 255 busy responses and 154
comments skipped for missing parents. Honoring the advertised delay and
resending the same event once produced the following full run.

| Synthetic workload                                               |                      Result |
| ---------------------------------------------------------------- | --------------------------: |
| Topics and comments committed                                    |                 220 and 289 |
| Skipped, refused, incompatible or unmapped                       |                           0 |
| Commit phase including 2 retries and 2,000 ms of requested delay |                 7,320.34 ms |
| Committed entities/s                                             |                       69.53 |
| Transition including verification                                |                 7,464.23 ms |
| Target SQLite / including ingress                                | 6,934,528 / 6,934,536 bytes |
| First 50 rows after server restart                               |                    21.96 ms |
| Repeated 50 rows                                                 |                     7.67 ms |
| One-row window                                                   |                     6.24 ms |

Each latency samples one signed subscription, description and decode after
authentication. Cold means a fresh server process with the existing database.
The OS page cache was uncontrolled. The projection has no detail or search verb.
The target excludes history and unrelated documents, so its size cannot predict
a production storage ratio.

The verifier reopened the synthetic source and used separate signed sessions.
Each authorized viewer matched 2,036 fields including issuers and minted parent
references. The outsider matched 509 hidden entities. All three had zero
differences. These checks exercise the protocol and mapping only.

## Integrity and next decision

The archive SHA-256 before and after was
`5ef18758ee45b55560e83711f37c7d2ff9b4dc94ec50cfc367da647bd9493d16`. The copy
SHA-256 matched the provenance record
`7e56b9498e264eccf7a6393dfd1783de6a6e508bd9bfae453a755fe5d7eaca08`. No source
sidecars appeared.

Before M12.3, obtain synchronized copies with authoritative labels, the ACL and
frozen viewer bindings. Review a carry map for durable arguments and linked and
inline comments, including historical author-name variants. Repeat the rehearsal
on each space with that inventory. Require nonempty independent field and
visibility comparisons, review any omitted rows and check the populated browser
views before accepting a switch.
