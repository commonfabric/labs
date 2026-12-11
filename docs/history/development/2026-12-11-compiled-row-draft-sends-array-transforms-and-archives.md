---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 54 language, host retirement and browser checks."
---

# Sending drafts, transforming arrays and protecting archived records

## Sending a draft

Tab Send captured its local text as a caller-supplied argument, ran the
ordinary durable handler with the authenticated actor, and used the tab stage
to clear the draft. With the HTTP response held for at least 125 ms, Chromium
showed the clear after 26 ms and restored the refused draft after 243 ms. An
accepted send cleared after 16 ms and appeared as committed after 186 ms.
A second pattern instance compiled with different table and field names passed
the same browser and restart checks. A durable change arriving during the
request preserved the outcome. When the server committed and its response
was lost, an exact retry returned one receipt and one visible message. The
refused text was absent from durable rows and request fingerprints.

The 634-byte tab stage used 48 bytes of transfer metadata. A principal can
choose any argument text and must still satisfy the ordinary durable handler's
checks. Only the local clear was predicted. The original FabriChat draft is
shared between the same person's tabs and has a revision. Its clear must
compare the accepted draft with the current draft. The local fixture did not
establish that behavior or change the FabriChat composer.

## Array processing

Dispatch Planner transformed a typed record array into scalar lists and
filtered those lists before saving a result. Two Chromium contexts observed
the result after a keyboard activation. A 128-element input survived reopen.
Malformed input, 129 elements and a reader write were refused. A prepared Wasm
probe measured 18.92, 64.48 and 246.73 µs for 1, 32 and 128 elements. This
subset accepted scalar-output maps and Boolean predicates over scalar filters.
Callbacks that read or write arbitrary rows remained open.

## Reusing public inputs in the browser

The first implementation sent the tab plan and all public inputs through
the worker message channel on each gesture and returned the unchanged public
rows. The worker now retains one public input frame and its verified plan.
A gesture supplies local values and a token for the frame. A change in public
rows or tab scope supplies a new frame. With twelve 2,000-character records
filed through the pattern's verb, twenty alternating local filter changes
reduced the median JSON size sent to the worker from 26,524 to 452 bytes and
the reply from 38,275 to 12,917 bytes. These are serializations of the
structured-clone messages. The worker round trip measured 0.60 and 0.55 ms.
The default Wasm profile measured 248,817 gzip bytes.

## Retiring archive-specific admission

The Topics display advanced from revision 31 to 32 with the same executable.
An immutable archive declaration directs native admission to check the
record keys a verified handler actually attempted to write, before redundant
patches are discarded. The same rule guarded Workshop Ledger. Unchanged
writes to an archived key were refused and edits to an allowed neighbor
succeeded. A 4,222-topic copy kept its payloads and ranks with zero rewritten
rows. Retained displays still require their old path. Current Web-link input
validation, archive ingestion and retained indexes still require Topics code.

The Build 52 Linux search check assumed that filing time disappeared when
secondary indexes were stripped. The authored clock row survived. The test
now checks identical search and activity data after rebuilding the current
plan, and runs the retained revision 29 separately to verify its missing-time
behavior.

[Tab Send](../../../row-patterns/samples/tab-send.tsx) ·
[Dispatch Planner](../../../base/pattern-compiler/test/fixtures/dispatch-transforms.tsx) ·
[Topics](../../../row-patterns/playable/topics.tsx)
