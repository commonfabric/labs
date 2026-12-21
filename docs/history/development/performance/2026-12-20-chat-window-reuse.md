---
status: historical
created: 2026-12-20
archived: 2026-12-20
reason: "Paired release measurements of directory delivery at cutover."
---

# FabriChat window reuse on Watershed

Reusing unchanged child windows cut sender traffic by 83% in a room with
10,000 messages. The median acknowledgment still took about 223 ms.

## What changed

The directory supplied a range covering the entire policy table even
for one subscription. The session treated every explicit range as a
mixed delivery and discarded the cached windows. The next send described
the unchanged children again.

The candidate used the existing mount references when a single range
covered the table and the policy named the sole delta's subscription.
The server still sent full windows for a new baseline. A change to the
policy position still required a new header.

## Paired measurements

Both release servers ran on Watershed (Linux, 32 virtual CPUs, 62 GiB RAM)
against disposable copies of the same synthetic fixtures over loopback.
A was `08fa7a23e2`. B added the range check in `SessionIds::batch`.
Both arms used the same client, WebAssembly and Chrome 159.0.8154.107.
Each fixture had one warmup pair and eight measured pairs, alternating
which server went first. The nearest-rank p95 is the maximum at this
sample count. Treat it as a description of this run.

The live service shared the machine. One-minute load was 0.26 before
the build and 2.00 during the run. A pause to investigate Topics fell
between the two browser series, during a separate wire sample. No
browser interval or reported work count spans the pause.

The [browser benchmark](../../../../runtime/client/scripts/bench-chrome.ts)
counts WebSocket payload bytes in both directions over the entire gesture.
The sender transmitted 6,423 bytes in both arms. Sender time ends at the
acknowledgment. Peer time ends at the benchmark's animation callback.
Neither establishes that the new message was visible above the composer.

| Messages and observer | Median bytes A → B | Median ms A → B | p95 ms A → B |
| --- | ---: | ---: | ---: |
| 100, sender | 78,156 → 12,704 | 66.6 → 67.9 | 72.9 → 72.7 |
| 100, peer | 37,520 → 5,227 | 90.8 → 92.0 | 96.0 → 97.7 |
| 10,000, sender | 79,666 → 13,546.5 | 222.2 → 223.1 | 226.4 → 233.3 |
| 10,000, peer | 38,337 → 5,848 | 240.9 → 248.8 | 255.0 → 253.0 |
| Four senders, two rounds, peer | 77,132 → 36,148 | 295.1 → 289.4 | 317.4 → 303.8 |

Median server RSS at the end of the browser runs went from 112.4 to
113.3 MiB in the small room and from 211.6 to 214.1 MiB in the large
room. Database sizes were unchanged at 9,555,968 and 23,707,648 bytes.

A separate [wire run](../../../../runtime/client/scripts/bench-wire.ts)
with `CF_WORK_LOG` recorded one send per server and room. Both arms
reported the same work within each room.

| Messages | Rows read | Pages read | Writer rows read | Writer pages read | Writer bytes written | Syncs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 90 | 60 | 69 | 86 | 309,032 | 5 |
| 10,000 | 102 | 72 | 69 | 159 | 696,312 | 5 |

The wire savings did not explain the latency increase with room size.
The extra writer work warrants a separate measurement of time spent
before delivery.

## Inputs and commands

The [fixture generator](../../../../runtime/client/scripts/bench-fixtures.ts)
at `08fa7a23e2` compiled the FabriChat, Home and Profile plans. It checked
the installed root against the compiled plan. The scale cases used
[generated messages](../../../../runtime/client/scripts/bench-chat.ts)
and a 50-message window. The larger room held three history partitions
of 3,000 messages and a live timeline of 1,000. The burst began with an
empty room and used the default FabriChat entry. These are generator
counts. The timing log did not retain an independent row census or plan
hashes. This was a delivery diagnostic, not a conformance run.

The following run log records the builds in `runtime/core` and the
driver invocation from the repository root. The temporary checkout
added `_paired.ts`, selected the fixtures above in `bench-fixtures.ts`
and patched the server launcher in `bench-install.ts` to read
`BENCH_EXE`. Those changes were local to the measurement.

```sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --release --bin cf --bin commonfabric-row-server --bin commonfabric-compiler
mkdir -p "$CARGO_TARGET_DIR/browser"
bash wasm/build-browser.sh "$CARGO_TARGET_DIR/browser/commonfabric_core_wasm.wasm"
# Save the first server, apply the session change, then build the second.
cargo build --locked --release -p commonfabric-core-server -p commonfabric-core-compiler
```

The run used `deno run --frozen -A runtime/client/scripts/_paired.ts`
in the temporary checkout. The driver called `prepare` in stress mode
once. It passed
each server path to the launcher in `bench-install.ts` through
`BENCH_EXE`, alternating A then B on odd iterations and B then A on
even iterations. For each layer and iteration 0 through 8, it called
`demo.serve` with a fresh copy and ran `wire` or `browserSample` at
zero added latency. After timing each fixture, it set `CF_WORK_LOG`
to a fresh path per arm and ran `wire` once with iteration 1 on each
server. It removed the variable before continuing.
