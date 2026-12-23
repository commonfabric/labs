---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Questions put to the owner and the decisions of 2026-12-22."
---

# Questions for the owner, and what was decided

The first part lists the questions as they were put to the owner, with the
options and the suggestion of the research. A question without an outcome was
open on 2026-12-22. The second part lists what the owner decided that day while
the first steps were built.

## Which form should broad reactivity take?

See [Broad reactivity](broad-reactivity.md).

- **Rules over changed rows, then a work queue.** Suggested. The first handles
  cheap reading, the second expensive work, on marked rows to begin with.

- **Limits on the existing rules only.** Smallest change. No batches and no
  shared budget.

- **Work queue only.** One new concept. Cheap reading would have to go through
  it as well.

_Outcome:_ the language comes first. A run at a time, a repeating run and a
settle time on the existing rules, and views that are kept current, are being
built. Rules over batches and the work queue come later.

## Whom does the importer host serve?

This decides the security work. A host holding Gmail tokens for many people
needs a yearly outside assessment by Google's rules.

- **One person or team per host first, designed so that a shared host is
  possible.** Suggested. It delays the assessment without a redesign later.

- **One shared host for everyone from the start.** Tens of thousands of accounts
  on one machine is the target from day one.

- **Only personal hosts.** Density then matters much less.

## How should messengers wake?

See [Importers](importers.md).

- **Test push first, then build a socket host for the rest.** Suggested. Push
  may remove the need for three of four.

- **Build the socket host now.** Should work for all four. Signal needs it in
  any case.

- **Keep the present processes until everything else has moved.** Four processes
  per person stay for now.

## How do Telegram's terms on AI apply?

Its API terms, section 1.5, restrict AI uses of API data. How they apply to a
person's own messages is open, and is to be settled before that importer moves.

## How should messenger protocols run as third-party code?

The other 25 connectors need only a pattern and a declaration. See [Modules and
crypto](wasm-and-crypto.md).

- **As modules, with the WhatsApp trial and a libsignal build now.** Suggested.
  Messengers stay in today's CFS process until it succeeds.

- **As confined native programs, started by push.** Uses today's libraries, but
  depends on push and costs more memory.

- **Leave messengers in CFS for now.** The other 25 connectors can move without
  this.

_Outcome:_ all connectors are third-party code in principle, and the platform
contains only general networking. The person who uses a messenger connector
decides whether to trust it. No trial has started.

## Whose OAuth registration should a connector use?

See [Importers](importers.md). Google ties the redirect address to a domain the
registering party owns.

- **The author's by default, the operator's for Google, the person's own as an
  alternative.** Suggested.

- **Always the operator's.** One rule, but every new service waits for the
  operator.

- **Always the author's.** Does not work for Gmail in practice.

_Outcome:_ open. The owner prefers the author of the importer, noted that OAuth
is tied to a domain and so may fall to the operator, and asked for both to be
explored.

## What does a stored reference to a person name?

Two active CFS designs disagree. See [Claims and people](claims-and-people.md).

- **A source record, identifier or page, with the group looked up.** Suggested.
  A merge or split rewrites nothing.

- **A key for each person, forwarded after a merge.** Simpler to read in stored
  rows.

## What should a model write as a tool call?

See [Code as tool calls](code-as-tool-calls.md).

- **The body of a pattern, with the wrapper added by the server.** Suggested.

- **A complete pattern.** Works today, longer to write.

- **Scripts in the sandbox only.** No labels per value.

## Which CFC questions should be drafted first?

Each changes what may be read or released, so the specification comes before
code.

- **Two limits per session: what programs read, what the model sees.**
  Suggested. Needed before programs may write.

- **A program written before reading anything, as evidence of intent.**

- **Who may see that two records are one person.** Suggested. Until then only
  the owner can.

- **A ceiling a search states before it runs.** Needed when agents search
  private and shared data together.

- **Labels on data that enters from outside (LABEL-102).** Suggested. Needed by
  every importer. Already pending.

- **One budget across labels, and whom standing work runs as.** Needed by the
  work queue.

## Which tests should run next?

Each has a result that would change the design.

- **Replay a recorded week through a simulated queue.** Suggested. Tests the
  largest saving without an engine change.

- **Load records and claims at real size into one instance.** Suggested. Tests
  whether step 1 of the [order of the
  move](intention-engine.md#order-of-the-move) is possible.

- **Memory of 10,000 idle connections in a small Rust host.** Checks the 15 to
  30 KB estimate.

- **Push for WhatsApp, Telegram and Google Messages with a test account.**

- **30 tasks as tool calls and as programs.**

- **wacore as a module against the same code natively, and a libsignal build.**
  Suggested. Decides whether messengers can become third-party connectors.

## Settled by the evidence

These were not discussed further. An incremental dataflow engine is not worth
bringing in, and neither is new syntax for models. The connector host runs
outside the server.

## What the owner decided on 2026-12-22

The numbers are steps of the
[plan](../../../plans/language-and-runtime-features.md).

- **Order.** The CFS transition and the current work on the intention engine
  finish first. Meanwhile the language and the runtime are improved from the
  bottom up.

- **Built-in converters (15, 16).** HTML to Markdown and MIME are built in, and
  should move to modules later. Expanding repeating events is too specific for
  the runtime and stays in a library.

- **Changed-row views (1).** The compiler stores a derived result only where it
  holds at most one stored row for each source row.

- **Timed runs (3).** `once` takes `{ at }`, and `every` takes a period of one
  minute at the least. A reminder sends the data as it is at its time, with the
  authority of the person who last changed the time or the event.

- **Settle time (4).** A run waits until changes have settled, for each label
  class separately, and uses the last value.

- **Daily limits.** These wait until the cutover. Until then two existing limits
  apply: 64 firings a second for each label class, and 32 steps in a chain of
  events.

- **Model calls (5, 22).** An author can pass a `key` to ask again although the
  prompt has not changed.

- **Labels of lists.** Each row of a simple `map` has its own label. Only what
  depends on the whole list, such as its length, has the label of all rows. A
  collection can permit a list to leave out rows that a reader may not see, and
  the documentation for authors has to say so (21).

- **JSON (11).** `JSON.parse` and `JSON.stringify` run in the browser as well as
  on the server. `decode<T>` checks one item at a time and returns a result
  shaped like that of `Promise.allSettled`.

- **Null (18).** `null ?? x` stays `null` for now, which differs from JavaScript
  (LANG-96).

- **Optional fields.** `mine?.note` stays legal where both parts can be absent.
  The rule that forbids it (LANG-18) leaves the specification with the change
  for step 18.

- **Mail import.** This is not a step of the plan and is measured separately.
  The log limit is raised, and rows are stored in the order of insertion, with
  ids and visible order unchanged.
