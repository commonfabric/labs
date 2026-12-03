---
status: historical
created: 2026-11-30
archived: 2026-11-30
reason: "Record of the deliberate contract break taken when a pattern's stored result schema began to keep the opaque markers its author declared."
---

# A pattern's result schema keeps its opaque positions

A pattern's result schema is what a reader of the piece's result reads it
by, and what setup stores beside the result. Building it stripped every cell
marker but a stream's and a database handle's
(`sanitizeSchemaForLinks`, `KeepAsCell.OnlyStream`), on the reasoning that a
result is read as values. An output an author declared `OpaqueCell<T>` was
therefore stored as a plain `T`, and every reader through the stored schema
followed the reference and read the whole of what it names.

The ruling this change implements (2026-11-29): a load or read follows a
link at an `unknown` position to the end of its chain and no further, and
follows nothing at an `OpaqueCell<>` position. A load made where the pattern
is in hand already stops there (the start's pre-sync reads the result under
a schema that keeps the markers). A reader that has only the stored schema
could not, because the marker was gone from it: `cf cell get` of a
3,800-row listing whose rows each carry their topic as an opaque reference
returned 24.6 MB, every topic whole.

The result schema is now built with `KeepAsCell.Unread`, which keeps what
`OnlyStream` keeps and the opaque markers too.

## What it breaks

`deno task pattern-compat` refuses one pattern in the tree,
`examples/indexed-topics/main.tsx`, over both of its recorded baselines:

- `result.select.topic: asCell changed`
- `result.selected: a schema alternative accepted previously is not accepted
  by the candidate`
- `result.titles.result: a schema alternative accepted previously is not
  accepted by the candidate`

Each is a position its source declares `TopicRef`, an
`OpaqueCell<TopicFields>`: a listing row's `topic`, and the `topic` a
`mention` or `select` event carries.

## What the break is

For stored data it is formal. The value stored at each of these positions is
a link under the old contract and under the new one, and no stored piece
becomes unreadable or invalid.

For a reader it is the point of the change. A reader through the stored
schema used to be handed the topic's fields at each of these positions and
is now handed a reference to the topic. A caller that wants a field of the
topic reads it through the reference, or through a position that declares
the read (`MentioningTopic.topic` in the same pattern is a `Cell`, and is
unchanged).

A piece set up before this change keeps the result schema setup stored for
it, markers stripped, and readers of it are handed what they were handed
before. Setup writes the schema, and repairs a stored one that differs from
the pattern's, so the stored schema changes when a runtime with this change
sets the piece up again: on a pattern update, or on a run of the same
pattern over the piece. A start of a stored piece does not set it up.

## Why it could not be done compatibly

The proof compares the cell marker at a position as part of the contract, so
a position that gains a marker is a changed contract whatever the stored
value is. The alternatives were to leave stored-schema readers following
opaque references, which is what the ruling rules out, or to store a second
schema beside the result for readers to load by, which adds a stored member
to every piece and leaves the result schema describing a read nobody is
meant to make.

## What was measured

- `pattern-compat`: the one pattern above, three paths, two baselines.
- `pattern-vintage`, `check-cause-assignments` and
  `check-baselines-append-only` pass unchanged.
