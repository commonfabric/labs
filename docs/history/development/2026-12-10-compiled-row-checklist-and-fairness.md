---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the evidence and limits of installed prediction, component reuse, request diagnostics and space fairness."
---

# Predicting Checklist edits and serving neighboring spaces

An installed Checklist could update a visible Done or Reopen control using
the compiled Wasm engine. The browser needed evidence that its authorized,
unfiltered window contained all the rows the verb required. The server bound
that evidence to the plan and session. When the input extended beyond the
window, the regular write still worked. Chromium held the write in transit
and observed the prediction in the editor while the independent reader still
saw the old value. Both converged after commit. A newer authoritative frame
invalidated a delayed worker reply. Per-field evidence and general offline
replay remained open.

The original and compiled renderers shared the input class, value access and
typed event interface. Each entry point registered the class after configuring
its own controller. Two original registration tests exposed why moving these
calls behind an indirect installer was insufficient. The complete legacy UI
suite passed after the correction. The input and button bundle source maps
included the base interface and excluded runtime-client, runner and html.
Other components and shell services still imported the existing runtime.

Source attribution presented two questions. An operator could identify the
source coordinates of a pure request guard that refused a durable event, even
after a restart. The compiler supplied an optional digest-bound map, and the
ordinary client continued to receive the existing refusal. A guard dependent
on stored rows or a preceding mutation did not qualify. General CFC attribution
required a ruling on what an observer could learn from a refusal. For child
state declarations the compiler also checked that defaults fit the rendered
row, field count and stored text limit before installation.

A pinned snapshot in one space delayed its neighbor's checkpoint in the serial
sweep. Two checkpoint workers and admission at each space's own snapshot gate
allowed the neighbor to park while the first gate remained held. A second
regression checked that the blocked reader left a shared read permit available.

On an Apple M5 Max with 93 open spaces, four clients measured writes in 92
neighbors. Six additional writers continuously filed topics in the remaining
space during two busy phases. Across 1,840 acknowledgements per condition,
neighbor p95 rose from 254.04 to 289.36 ms. The largest individual neighbor
p95 ratio was 1.73×. The first twelve-way cold start exceeded the test client's
five-second timeout. A separate 100-space run under load also exceeded its
held-lock overlap deadline. The warm measurements did not qualify either cold
start, long-running handlers, migrations or the reference hardware.

The revised scheduler also completed 100,000 paced events, with a durable
receipt and batch record for each and 24 ingress reservation transactions.
Two continuous readers completed 340,187 requests. The sampled WAL peaked at
16,784,912 bytes against the 64 MiB trial bound. Writer p50 was 4.08 ms and
p95 was 9.98 ms. The longest write took 537.08 ms and the longest read took
330.65 ms. Sustained saturation and externally pinned SQLite readers still
lacked the same bound.

A shorter, instrumented repeat made the tail visible. Across 736 quiet events
per condition, the p95 from admission to a blocking writer rose from 0.23 to
31.47 ms during contention. The longest busy wait was 665.75 ms. Pooled HTTP
p95 rose from 84.18 to 108.04 ms. Each space contributed eight samples per
condition, so its estimated p95 was its maximum. The worst neighbor ratio was
15.13× in this repeat. The combined trials left the fairness target open.
