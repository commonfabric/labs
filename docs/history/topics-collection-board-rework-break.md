---
status: historical
created: 2026-11-28
archived: 2026-11-28
reason: "Decision record for the Topics board's contract break when the collection board returned after its rollback: the listings read as rows of one query, numbering by a counter, a number column for lookups, and the removal of `namesTable`, `backfillNames`, `crossrefs` and `crossrefIndex`."
---

# Topics collection board rework: contract break

#10025 moved the Topics board (`patterns/apps/topics/main.tsx`) to an indexed
collection and #10295 reverted it the day it merged
([the rollback record](topics-indexed-collection-rollback.md)). A rehearsal of
the migration on a copy of the team's board, 3,774 topics, followed. The
collection board came back with the owner's design changes below, and this
record covers what those changes remove from the board's published contract.

## What changed

- **`topics`, `index` and `mentionable` are the rows of one query.** Each was a
  computation over the collection's member rows, stored as a second document
  per topic. Each is now the query's result as it stands: the statement
  selects every column under the name its readers use. A row carries its topic
  as a reference (`topic`, and `piece` for the mention universe) beside the
  scalars a listing shows, and is no longer the topic itself. The three are
  absent until the query has returned, so the result no longer requires them.
- **Numbering is a counter.** The board holds the last number it gave out in
  one cell, `lastNumber`. `addTopic` and the composer's submit read it, add
  one and write it back in the transaction that creates the topic.
- **A topic is found by number with a query.** The collection mirrors the
  topic's stored `shortName` into an indexed integer column, `number`. The
  topic keeps publishing the string: its header, the editor's `#42` completion
  and `recordName` read it, and an integer copy on the topic would be a second
  value to keep equal to the first. The column's integer affinity stores the
  decimal string as an integer.
- **`namesTable` and `backfillNames` are removed.** The table was a reverse
  lookup derived from the namespace map, one row per topic, and the verb
  numbered topics the map lacked. The counter numbers every topic at its
  create, and the number column finds a topic or its number. The readers were
  moved first: `scripts/topics-recreate.ts` asks the collection which numbers
  a board holds, and the `deno task topics` client queries the collection of a
  board that keeps one and still reads the map of the list-based board, which
  the team's board on Estuary is until it is migrated.
- **`crossrefs` and `crossrefIndex` are removed.** They served topics on the
  earlier `topic.tsx`, which read the board's graph. A topic on this pattern
  asks the collection for its own backlinks, and a board on this pattern is a
  fresh recreate, so it holds no topic that reads either.

- **The `names` map's entries are opaque cells.** The board's input declared
  the map `Record<string, unknown>`, the shared `NamesMap`. It now declares
  `Record<string, OpaqueCell<TopicSummary>>`, and the create handlers hold it
  write-only under the same type. A load follows a link at an `unknown`
  position to the end of its chain, to learn whether the position holds
  anything; on the rehearsal board the start of the board read about three
  documents for each of 3,776 entries through the map. The owner's ruling is
  that a load follows none at an opaque cell. The runtime change that makes
  loads do so is a separate pull request, and at this record's date a load
  follows both, so the declaration alone changes no load. The compatibility proof reports the change as
  `argument.names.*: asCell changed` over every baseline whose input carries
  the map. No stored map reads differently: a create writes its topic at its
  key with `names.key(name).set(piece)`, which stores a link, and a link is
  what an opaque cell reads from.

- **The published `names` and the mention rows' `piece` are opaque cells
  too.** The board published `names` under the shared `NamesMap` and each
  `mentionable` row's `piece` under the shared `MentionableRow`, both
  `unknown`. It now publishes the map as `PublishedTopicNames`, whose entries
  are `OpaqueCell<unknown>`, and the rows as `TopicMentionableRow`, whose
  `piece` is `OpaqueCell<TopicSummary>`. The published map's entries are
  cells of `unknown` and not of a topic because a stored result schema
  describes a cell-typed position by what it holds: published as cells of a
  topic, a reader of the stored schema was handed a projection of each
  topic, which the vintage replay reported as state the newest pinned
  vintage held under `names`. On the
  rehearsal board, with the runtime change merged, a load of the board's
  result read 11,558 documents in 7.8 s with both as they were, 7,761 in
  7.4 s with the map's entries opaque, and 3,964 in 0.53 s with the mention
  rows' `piece` opaque as well. A pattern's stored result schema keeps its
  opaque positions ([that change's record](stored-result-schema-keeps-opaque-break.md)),
  so the board's contract marks each row's `piece`, and each listing row's
  `topic`, opaque. Over the one baseline recorded while the stored result
  schema dropped those markers, the compatibility proof reports
  `asCell changed` at those five paths, which
  `tasks/pattern-compat-accepted-breaks.ts` accepts under that change's
  record; over every earlier baseline it blames the listings whole, which the
  entries for this break forgive. It blames no path for the published
  `names`. The editor reaches a row's topic by the address of `piece`
  and never through its value, so a picked completion stores the same topic.
  The shared types are unchanged.

## What was kept

- The `names` map, as an input and an output. The owner's direction was to
  remove it unless a reader could not be served by a query, and one cannot: a
  `top` slug is bound to the map, and the runtime resolves `top/42`, in `cf`
  and in the shell, by reading the map at that key. Each create writes its
  topic under its number and reads no key, so the map no longer takes part in
  numbering, and nothing on the board reads it. Whether `top/<n>` addressing
  should move to something a collection can serve is the open decision.
- The topic's `recordName` verb. Nothing on the board sends it now that every
  create passes a number in, but it is a published verb of the topic, and
  removing it is a break of every topic's contract that nobody decided.
- The board's `naming` declaration, which still describes its numbers.

## Disposition of deployed pieces

No board runs the collection board: the team's board on Estuary runs the
list-based board, and moves by export and recreate on a fresh board
(`scripts/topics-export.ts`, `scripts/topics-recreate.ts`). A board updated in
place to this pattern would show none of its topics, as the pattern's README
says, and would lose the outputs above.

The accepted break in `tasks/pattern-compat-accepted-breaks.ts` forgives
`result.topics`, `result.index` and `result.mentionable` no longer being
required, and the four removed outputs, over every baseline that publishes
them. It forgives `argument.names.*` over every baseline whose input
carries the map. Baselines an earlier entry already names carry the same paths in that
entry, since the gate reads one entry per baseline.
