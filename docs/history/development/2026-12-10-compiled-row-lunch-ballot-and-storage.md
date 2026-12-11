---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record how the ballot compared with the original pattern, which upgrades preserved populated data and which measurements informed the release."
---

# Keeping a lunch ballot in place

The original Lunch Poll had a ranking and a separate ballot in option order.
Sorting the voting cards moved a control away from a voter immediately after
they clicked it. The rewrite now joins the current rank to each keyed card and
keeps that card in insertion order. The visit list follows the ballot. The
winner requires at least one vote. Participant names, today's totals, the join
prompt and host controls come from the installed pattern. We chose a collapsed
ranked summary to leave room for voting on narrow screens. Profile-linked
chips, named voter swatches and generated, saved cuisine art were still missing.

Chromium measured the top edge of the first enabled choice in a joined poll
with unchanged fixture data. At 320 × 760 it moved from 1,065 to 524 CSS pixels.
At 390 × 844 it moved from 982 to 524, and at 1280 × 900 from 869 to 403. All
three choices fit across the narrowest screen. Independent voters exercised
casting, recasting and withdrawal. A copied populated upgrade from lock
revision 12 to 13 kept the V7 executable, option keys, ballots and receipts.
The visit renderer also corrected a civil day number previously shown as a
timestamp in January 1970. The original pattern source supplied the comparison.

## Converting one stored relation

Reinstalling a field-locked plan retained its existing JSON rows. An explicit
stopped conversion validated every row, including duplicate fields, before
switching the relation to typed columns in one transaction. The tested relation
was public and writer-owned. Injecting a failure after deleting the old rows
restored the prior state. Across restart and restore the same event replayed its
exact receipt. One local run converted 10,001 rows in 430 ms. A five-row indexed
read took 64 SQLite VM steps with typed columns and 43 on the existing JSON
expression index. The shared server needed only the Lunch display upgrade.

## Checking which floor the report used

The M0 report had selected the sqlite-vec experiment for the implemented
ordinary-table vector search and omitted supplementary cases from its verdict.
The corrected report requires the supplementary evidence and selects F23 for
the chosen implementation. Reprocessing the local 300-sample measurements gave
66.897 ms median and 84.006 ms p95 at ten classes. At 1,000 classes the F23
median was 71.079 ms and p95 was 86.926 ms. These local runs did not qualify
the reference hardware or storage medium.

## Reopening a dialog

The original Chatbot's four assertions passed against its original runner.
The compiled sample exercised a local connector and one caller's stored
transcript. Two tabs saw Clear, a response arriving after Clear stayed hidden,
and a fresh browser recovered the post-Clear conversation after host restart.
The first version had cleared only browser state. Its upgrade preserved the
old receipts and began new durable history with an empty transcript because
old Clear positions could not be reconstructed. The model received the explicit
prompt. Model selection, attachment tokens and sending previous turns remained
open. The separate FabriChat trusted UI ruling was still outstanding.

## Browser download budget

The prior GitHub build compressed the cold Wasm module to 250,026 bytes against
a provisional ceiling of 250,000. The same source compressed to 249,407 bytes
locally. Changing the Wasm release profile from LLVM's size setting s to z
reduced the local cold download to about 235 KB. On one local Node run of 1,000
prepared Lunch votes per build, median/p95 evaluation moved from 0.070/0.125 ms
to 0.103/0.158 ms with matching results. We retained the ceiling and chose the
smaller download. This experiment measured the local evaluator only.
