---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for search across patterns as of 2026-12-22."
---

# Search can be a thin pattern once two finished pieces are connected

The runtime already searches one pattern's own text quickly and with correct
labels. Search over many different patterns exists as tested library code that
the server does not use. Matching new rows against standing queries can be
written in a handler for a small set, and needs one new match mode to be
precise.

## What works and what does not

| Search | State | Detail |
| --- | --- | --- |
| Text over one collection | Built | 1.9 ms for a rare word and 64 ms for common words over 215,000 messages with bodies (recorded client medians). Hidden rows change neither scores nor timing. |
| Text after a `filter`, `map`, union or skip | Partly built | The store supports it, the compiler does not use it. The search recomputes instead and is refused above 4,096 rows. By reading the code, `cf-gmail-messages` and `cf-pattern-browser` are on this path. |
| Instances of different patterns | Library only | `exec/src/members/`, called only from tests. It covers one row per instance, so a mailbox of 100,000 messages in one instance is not covered. |
| Vectors and embeddings | Library only | No embedding provider can be configured on the server. |
| Across spaces | Specified | SEARCH-37. A pattern also has no way to list the spaces a person can read. |
| Find an instance or verb that can do something | Absent | READ-9 says there is no catalog. |
| Which standing queries does this new row match? | By hand | A handler can search the standing queries with the text of the new row. Nothing serves it at scale. |

CFS runs about 54,000 lines of search service today, not counting tests. Its two
embedding model processes use about 3.8 GB on one production instance, and each
acceptance instance starts its own set.

## Option A: every pattern exports a standard searchable shape

```tsx
// NEW: a shared type in the pattern library. No language change.
export interface Searchable {
  title: string;
  text: string;
  kind: string;
  at: number;
}

// Any pattern returns these fields beside its own exports.
return { ...exports, title: state.name, text: state.body, kind: "note", at: state.editedAt };

// The pattern at the space root is the search. All existing syntax.
interface Board {
  members: PerSpace<Default<Searchable[], []>>;
  query: PerSession<Default<string, "">>;
}
const hits = searchText(members, query, {
  fields: (m) => [m.title, m.text],
  weights: [3, 1],
  prefix: true,
}).slice(0, 20);
```

Advantages:

- The search is an ordinary pattern of a few lines
- Results are as fresh as the commit
- Mostly wiring existing library code into the server

Limits:

- One searchable row per instance
- Each pattern has to opt in
- Changing the export of a common pattern rebuilds a row for every instance

## Option B: the platform keeps an index per space from declared rows

```tsx
return {
  ...exports,
  // NEW: many searchable rows from one instance.
  searchable: Searchable.from(messages, (m) => ({
    title: m.subject, text: m.body, kind: "mail", at: m.sentAt, ref: m,
  })),
};

// NEW: a fixed view that every space offers.
const rows: Wish<SearchRow[], "space", "searchable">;
const hits = searchText(rows.filter((r) => r.kind === kind), query, {
  fields: (r) => [r.title, r.text],
}).slice(0, 20);
```

Advantages:

- Covers large collections such as mail and claims
- The same rows can list verbs, which gives an agent tool discovery
- Text is indexed where it lives and not copied

Limits:

- Needs a new clause beside VIEW-77 and an extension of READ-2
- A changed declaration needs a background index build

## Option C: a home pattern merges the spaces

```tsx
// NEW: reading an export of each space in a list.
const lists = spaces.map((s) => s.root.search(query).slice(0, 50));
// Reciprocal rank over short lists is plain JavaScript.
const merged = mergeByRank(lists, { k: 3 }).slice(0, 20);
```

Advantages:

- Each space keeps its own labels and statistics
- Sleeping spaces wake in parallel, at a recorded 29 to 50 ms each

Limits:

- Merging by rank treats the best hit of a tiny space like the best hit of a
  large one
- There is no limit yet on how many spaces one query may read

## Option D: an outside index behind a connector

```tsx
const hits = fetchJson<Hit[]>({
  url: query === "" ? undefined : `/search?q=${encoded}`,
  sink: "index",
});
```

Advantages:

- Any model and any reranker
- Works for stores that stay outside the fabric, such as msgvault's

Limits:

- A second copy of private text whose labels the runtime cannot check
- Results lag behind the data

**Recommendation: A and B as one feature, C across spaces, D only for stores
that stay outside.**

Start with A, because it needs no new clause. Start with text search and add
vectors later. On 100 recorded CFS queries the mean reciprocal rank was 0.700
for text alone and 0.701 with vectors, and only paraphrased queries gained.

## Search in reverse: which standing queries match a new row

The intention engine asks which wants a message bears on. The claims pipeline
asks which claims a new fact touches. Both can be an ordinary search with the
roles swapped: index the standing queries, and search them with the text of the
new row.

```tsx
// Adapted from a handler that passed its test. It runs in the event that brings the message.
const arrive = handler<{ text: string }, State>(({ text }, state, { time }) => {
  const hits = searchText(state.watches, text, {
    fields: (w) => [w.words],
    match: "any",          // NEW would be "covers": every word of the watch occurs
  }).slice(0, 5);
  for (const hit of hits) {
    if (hit.row.active) state.candidates.push({ watch: hit.row, text, at: time });
  }
});
```

Five limits apply as the runtime stands:

- The example keeps the five best matches and drops the rest. A real handler has
  to store the overflow for another step.
- One shared word is enough for `any`, so many candidates are wrong. `covers`
  would fix this, and it must not use statistics over all watches.
- One event can search 2,000 watches for one message. With five messages it ran
  out of fuel.
- As a view, "for each message, search the watches" is refused. It has to be a
  handler, or a [rule over changed rows](broad-reactivity.md).
- Any search that is held open recomputes at every commit that changes a row it
  may read. An index of the words in held searches would fix this and also
  answer the reverse question. The cost is that scores would use slightly older
  statistics.

## A label question that affects agents

Each hit carries the combined label of everything the search counted
(SEARCH-13). If an agent searches a corpus of public notes and private mail, a
public note comes back labeled as private mail, and the agent's later writes are
restricted by data it never saw.

The proposal is to let a search state a ceiling before it runs. The statistics
then come only from rows under the ceiling, and the hits carry no more than
that. This changes a CFC decision, so the specification comes first.
