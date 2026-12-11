---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 39 candidate proofs for captured handler values, child and query inputs, and authored Topics detail."
---

# Capturing values and passing inputs to patterns

## Handler and composition choices

Stock Adjustment stores a quantity, reads it, writes a replacement and uses
both values in an audit row. The old compiler rejected this handler because
inlining its read could change the value. Scalar captures now have verified
lexical slots. A read after the write can see the staged value. A refused
adjustment discards its mutations. On an installed SQLite copy, the history
retained 4→10, then 10→12, an exact same-session retry, and 12→14 after reopen.
The capture limit is 32. Capturing whole relations is separate work.

Nested stateful cards accept typed scalar inputs from their parent or a
separate consumer of the checked child. Renaming the parent updates the card
title. The bound verbs still derive their target and authority from the row.
The native verifier checks the declared inputs and parent projection.

Route Board uses the same statically applied results pattern with two query
inputs: public departures and issuer-scoped reminders. Two actors have
independent route selections and see their own reminders. The source calls a
bounded equality query using the current argument. Full snapshot evaluation
took 0.48, 2.65 and 27.90 ms median in native IPC and 1.40, 6.59 and 62.82 ms
via Wasm with 100, 1,000 and 10,000 unrelated rows per provider. Two rows were
returned per provider. Native and Wasm matched an independent JavaScript
oracle. Efficient installed point and range reads, independently stored
providers and durable query bindings remain additional work.

## Author-visible text and item detail

A pattern can interpolate strings, safe integers, Booleans and null into
derived values or verb writes. String addition uses the same bounded result
builder. The catalog fixture compares its labels with ordinary JavaScript.
Authored JSX also supports string interpolation and JavaScript UTF-16 slice
positions. A separate Field Specimens installation rendered a slice containing
an astral character in Chromium. An attempted rewrite of FabriChat's member
label exposed an important boundary: a Principal is opaque in the pattern
language. The display adapter still formats that identity.

Topics display 19 moves result-state selection from the named adapter to its
authored search bindings. A refused filing retains the search filter. Display
20 uses the general selected-item state and authorized scalar detail fields to
render the heading, body, editor defaults and loading state. Workshop uses
the same bindings under another name. Discussion, link presentation and older
display compatibility still have workload-specific code.

## Size and performance decisions

With Build 38 as the matched control, we measured three alternative Wasm
builds. Release Rust with size optimization level s was 266,875 bytes gzip,
and optimization level 2 was 330,597, against 249,733 at the existing level z.
Binaryen 123 with Oz reduced the decoded file from 804,361 to 632,023 bytes,
but increased its gzip size to 254,285 bytes. The 4,000-line computed read
took 12.12–12.72 ms median in two trials after Binaryen and 14.16–16.26 ms
before. We retained the existing toolchain and wire-size gate.

The handler decoder now reads the verified mutation shapes directly without
first constructing a second tagged mutation tree. The complete capture and
text-expression candidate passed the default Wasm guard at 238,346 bytes
gzip. Its browser module remains on the ordinary release path.

The Build 38 CI run reached the Chromium suite and hit the job's 15-minute
timeout. GitHub's check annotation confirmed the timeout, and no newer commit
had replaced that run. We raised the limit to 25 minutes so the browser suite
can finish. [Timed run](https://github.com/commonfabric/labs/actions/runs/48744205235)

## Deployment

Release `6e4700b54129009d1c4f673ca7f1672f5c3f63ee58f6407811d7b080cdf1ded8`
passed the copied-database voting rehearsal. The live switch preserved every
archived topic (4,222) and receipt (68). Chromium opened the authorized first
frame at five live addresses and read archived topic 2884 through Tailscale.
The tracker displayed all four host-code rows without horizontal overflow at
390 and 1,440 CSS pixels.

[Handler fixture](../../../base/pattern-compiler/test/fixtures/stock-adjustment.ts) ·
[Query input proof](../../../runtime/core/tests/composition/query_inputs.py) ·
[Nested placement proof](../../../runtime/core/tests/composition/nested_occurrences.py)
