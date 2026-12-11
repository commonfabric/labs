---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 56 composer, language and delivery decisions."
---

# Sending FabriChat drafts and preparing route labels

## Main room composer

Each authenticated writer could keep a main-room draft across tabs and server
restarts. The authored textarea supplied a single text argument to a verified
writer for the caller's own row. The native verifier checked the event and row
shape at install. The generic renderer held text during IME composition and
while saving. Initially the entire form became inert during the debounce
interval, so pressing Enter immediately after typing could lose the keystroke.
The binding waited for the same text to become authoritative before submitting
in the current writable scope. Shift+Enter preserved a newline.

The old text and file verbs remained callable. Adding a new pair of verbs let
the compiled handler clear the draft matching the submitted text and revision
inside the message transaction. The attachment service verified the optional
write to the authenticated actor's draft row. With a storage failure after
message evaluation, the file, message and draft clear all rolled back. A retry
after restart returned the original committed receipt. The executable digest
changed from 945b8645 to 5d552901. A stopped rehearsal on a live-store copy
advanced revision 18 with two initialized instances and zero rewritten rows.
Thread-reply and edit-message text remained local. File selection remained local
until the caller chose to send it.

The differential fixture compared the compiled FabriChat with its source for
three viewers, including equal text saved at different revisions and another
member's draft. The install test used the retained revision 7 presentation
wrapper around an otherwise valid checklist. Reading that wrapper from the
serving revision had coupled the admission test to the old UI.

## Delimited text and Wasm delivery

Route labels split text on a literal string or a string supplied by the event,
trimmed each part, filtered empty labels and joined the results. The isolated
installed test accepted 128 parts and refused an oversized operation atomically.
The JSON row engine could carry Unicode scalar text. Splitting an astral
character into unpaired UTF-16 surrogates remained a gap for local arrays.

A general Binaryen size preset increased the transfer size. Four narrower
passes removed duplicate functions, merged similar functions and blocks and
cleaned up redundant instructions. In the isolated parsing build they reduced
the eager download from 251,437 to 242,208 gzip bytes. At 128 labels the
prepared evaluation took 87.77 µs median and 101.42 µs p95 before the passes,
and 79.02 µs median and 84.85 µs p95 after. The combined build's three modules
used 242,204, 102,010 and 171,797 gzip bytes. Packaging checked the optimizer
inputs and the size of the compressed asset it actually served.

## Topics search and detail

The compatibility detail URL reused the authored item reader for current
boards while retaining its response shape and stamps. Fetching activity for
20 already ranked hits changed from one query per hit to one indexed query.
On a 4,222-topic copy the isolated SQLite lookup fell from 61.833 to 22.916 µs
median in 2,000 samples per condition. Eight search queries, the first 50 board
rows and 14 archived details matched the comparison release. This measurement
excluded HTTP and rendering. The snapshot importer continued to stage the
historical format before its stopped upgrade.

## Outside gate

M7.7 requires a ruling on trusting the verifier to admit static flow
derivations. The tracker counted that package as an outside gate. The
implementation continued to use dynamic labels. This changed the accounting
to six outside gates without changing a runtime decision.

[FabriChat](../../../row-patterns/playable/fabrichat.tsx) ·
[Route labels](../../../base/pattern-compiler/test/fixtures/route-labels.tsx) ·
[Compiler milestone](../../plans/compiled-row-runtime/m7-compiler.md)
