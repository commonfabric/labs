---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Search in CFS and in the compiled row runtime on 2026-12-22."
---

# Search and retrieval, in cfs and in the row runtime

Read at labs `c0eef4fdc2` and cfs `3171f5f593` (branch row-runtime), 2026-12-22.
I built and ran nothing. Statements about code come from reading it and cite a
file. Figures name their source.

## Conclusion

1. **The runtime serves one kind of search well: text search over the stored
   string columns of one pattern.** It is indexed, bounded, and correct about
   labels. Recorded on a loopback client: 1.9 ms for a rare word and 64 ms for
   common words over 215,000 messages with bodies.
2. **What the wants engine and claims pipeline need is mostly specified, and
   partly written as library code, but no served pattern can reach it.** This
   covers search over instances of different patterns, filters, unions, `skip`
   mode, vectors, embeddings, `Kept` collections and search across spaces.
3. **Any step between the collection and `searchText` turns the index off.** A
   `filter`, `map`, union or `listWithSkip` makes the search recompute, and a
   recomputed search is refused past 4,096 rows. Two cfs patterns on row-runtime
   are written this way today.
4. **Recommendation: a standard searchable export (option a), a platform index
   over it (option b), and a thin pattern at each space root, with a thin home
   pattern that merges spaces by rank (option c).** The spec already has the
   mechanism for the index, the interface relation (VIEW-77, VIEW-78,
   SEARCH-14). The first two steps are finishing existing clauses, not inventing
   new ones.
5. **An agent needs a decision on the label of a search result.** SEARCH-13
   gives every hit the join of all counted rows, so one hit from a mixed corpus
   carries the most confidential class in it.
6. **Nothing supports standing queries matched against new rows.** The useful
   form can be written as an ordinary search in the other direction (index the
   standing queries, search them with the new row's text). It needs one new
   match mode. A term dictionary for held searches would also reduce
   over-triggering of every maintained search.

## 1. Search in cfs

### Indexes

Sizes are from one production instance, measured by me on 2026-12-22 with
read-only SQLite counts and `ps`. Counts and store sizes are rounded; memory per
process is exact.

| Index | Engine and place | Content | Size | Embeddings | Update and freshness |
| --- | --- | --- | --- | --- | --- |
| Retrieval index | Deno sidecar, SQLite FTS5 (`unicode61`, prefix 3 and 4) and sqlite-vec; `src/services/retrieval-index/` | 14 sources: File Cabinet, mail, calendar, Drive, chat connectors, people, looms, moments, wants, record artifacts, text projections of pattern panels | About 150,000 artifacts, 210,000 text units; `index.db` 1.6 GiB, of which FTS 4% and vectors 31% | Qwen3-Embedding-0.6B, first 256 of 1,024 dimensions, llama.cpp on Macs; `gemini-embedding-2`, 768, through the gateway on cloud hosts; SigLIP2, 768, for images. About 20% of the units embedded | Complete-snapshot fold per source, on a debounced nudge, with a pass every 15 minutes. A read never waits. Answers report coverage per source |
| Neighbor index | One SQLite per person, FTS5 and vec0; `src/lib/wants_ledger/neighbors.py` | Sent mail, threads, action items, wants, messages, artifacts, patterns | About 250 MiB; about 47,000 rows, 90% of them messages | Same text model | Written by the wants and moments loop |
| msgvault | FTS on message bodies, separate `vectors.db` | Mail, one store per mailbox | 0.75 to 11 GiB per store | 256-dimension chunk vectors, made through the sidecar's model | Written by msgvault; cfs attaches read-only |
| Connector stores | SQL substring, regex, or a private FTS (Apple Notes, Reminders); `src/lib/connectors/search.py` | Each connector's records | Not totaled | None | Read directly |
| Person inbox | One SQL statement per store; `connectors/shared/person_inbox_queries.py` | Messages with one person | No index of its own | None | Read directly |
| Quick switcher | Local projection plus the committed index | Names of looms, people, files | Not measured | None | 750 ms deadline for type-ahead |
| Pattern index | An external service, or a `publications` view of one configured instance (`watershed-runtime/branch.md`, "Discovering published patterns") | Published patterns | Not measured | None on the row server: name substring and tags | Read directly |

Code size without tests is about 54,000 lines for the sidecar, 6,000 for
`loom_retrieval_index.py`, 8,700 for `src/lib/search/` and 2,700 for the
connector fan-out.

The embedding models dominate memory. On that instance the passage model used
2,864 MB, the query model 949 MB, the reranker 66 MB and the sidecar 398 MB.
Each acceptance instance starts its own set.

### Entry points

| Caller | Entry | What it searches |
| --- | --- | --- |
| Person | Search pane (`POST /search-pane/search`), quick switcher, `loom search` | Hybrid index; names; the umbrella |
| Agent jobs | `search.query`, which jobs are told to run first (`carry_instructions.py:84`); `artifact.find` | The umbrella (`src/lib/search/umbrella.py`): index, body lane, connectors |
| Wants engine | `near` in briefs and triage; `pattern_neighbors` for pattern offers | Neighbor index |
| People review | `people_investigation_retrieval.py` | File Cabinet only, lexical only. It refuses when the index is not current with the source |
| Unified inbox pattern | `src/patterns/cf-unified-inbox/core.ts` | Person inbox SQL |

### Ranking and merging

- The umbrella has four lanes (exact 5, authored 20, constructed 10, mirrors
  50). It uses reciprocal rank fusion (RRF) inside a lane with k=3, takes lanes
  in turn, folds threads, and can rerank 30 pairs.
- The neighbor index fuses with k=60 and admits by a cosine floor. Recorded:
  fusion placed a mail's later card in the first ten 98% of the time, against
  89% for cosine alone.
- `artifacts.md` step A9 puts up to three records that hold every query word
  before other results. It is described there as an interim form of the search
  over claims.
- **Vectors help only paraphrases.** On 100 recorded queries, mean reciprocal
  rank was 0.700 lexical and 0.701 hybrid with k=3. Paraphrase queries rose from
  0.531 to 0.558. Text search first, vectors later, loses little.

### Latency (recorded)

| Path | Figure | Document |
| --- | --- | --- |
| Hybrid pane, models warm, M2 | p50 359 ms, p95 538 ms; 1.75 s after the models slept | `fabric-retrieval-index/retrieval.md:711-724` |
| Index keyword search | median 93 ms | `search-two-tier/msgvault-body-lane.md:407` |
| Mail body lane, 100,000 messages | p50 32 ms, p95 73 ms | same |
| Rerank | p50 196 ms, worst 400 ms, M2 | `fabric-retrieval-index/retrieval.md:639` |
| Old connector fan-out | 26 to 150 s, with timeouts | `search-two-tier/plan.md` |

### Access

- The index is for one person.
- Agent runs get a facet lens (`loom_facet_scope.RunScope`). It narrows the
  sources and filters the hits.
- A platform index should carry a label on every unit, apply a requested ceiling
  before it ranks and before it cuts the list, and keep word statistics per part
  (SEARCH-12, SEARCH-15). A filter applied after a limit can return too few
  hits.
- `search_hit_facts.py` attaches a confidentiality clause and an injection
  caveat to each hit for the harness.

## 2. Search in the runtime

### What an author writes

`searchText(rows, query, {fields, weights, match, prefix})` returns `{row,
score, spans}`; `nearest(rows, key, target, {metric})` returns `{row,
distance}`; `embed({sink, text})` returns a pending, result or error value.

- **Tokens** (SEARCH-7): case folded; marks removed for Latin, Greek and
  Cyrillic; one token per character for Han, kana, Thai and similar scripts. No
  stemming and no stop words. The query has no syntax: no phrases and no
  operators (SEARCH-10).
- **Ranking:** BM25 with k1=1.2 and b=0.75, over weighted fields. No recency
  term.
- **Bounds:** 1,000 results (D46, SEARCH-44) and 10,000 scored matches, newest
  index entry first (D47, SEARCH-46). A connector that fills a store from newest
  to oldest therefore gets its oldest records scored. The spec lists this as
  open.

### Built, partly built, only specified

| Feature | Clause | State | Evidence |
| --- | --- | --- | --- |
| Text search over one stored collection | SEARCH-14 to 20, 43, 46 | **Served** | `store/src/search/`, `server/src/exec_core/text.rs`, `exec/src/eval/query/postings.rs` |
| Search across sibling instances of the same lineage | SEARCH-14 | **Served** for a root directory | `exec_core/text.rs` (`directory_site`), `projection.rs:522-560` |
| Filter by `===`, `map`, union | SEARCH-38, 39, 42 | Store supports equality parts and unions; compiler and executor do not use them | `compiler/src/lower/view/list.rs` ~2040-2100 emits `filter: None` on a bare scan only; `postings.rs:74-140` |
| `skip` mode | LABEL-40, 91 | Store has `RowMode::Skip`; the compiler does not index it | `list.rs` tests `pipe.skip.is_none()`; `postings.rs:82` requires `Strict` |
| Search over instances of different patterns | VIEW-77, 78, 85; SEARCH-14 | **Library only** | `exec/src/members/{interface,search}.rs`; the only callers I found are in `exec/tests/mixed_refs.rs` |
| Vector index | SEARCH-24 to 29 | Library in the store; the server never maintains it. `nearest` scans rows | `store/src/vectors/`; no use found in `server/src` |
| Embeddings | SEARCH-30 to 33 | Request path exists; no provider binding outside tests | `exec/src/effects/embed.rs`; `launch/sinks.rs` has protocols Http, Post and Model only |
| `Kept` collections | LANG-83, SEARCH-40, 41 | Type accepted; lowering sets `kept: None` | `compiler/src/types/annotations.rs:898`, `store/src/kept` |
| Across spaces | SEARCH-37 | **Not built** | No reference found |
| Percolation | None | **Not specified, not built** | `exec/src/eval/invalidation.rs` routes key ranges only |

Fields must be required strings with no integrity requirement
(`ir/src/plan/query.rs`, `can_index_text`). An optional text field turns the
index off.

**The recompute limit.** Without the index a search holds its input in an array
bounded at 4,096 elements (`oplib/src/collections/mod.rs:57`). The recorded mail
workload shows it: at `046ace6543` (December 16) a search over 10,000 rows was
refused with `budget`, `elements`, 4096. At `69c97ce59e` (December 20) the same
search answers in milliseconds, which I attribute to the index.
`cf-gmail-messages/main.tsx:168,235` and `cf-pattern-browser/main.tsx:126` in
cfs search the result of a `filter`, so by the code they are on the recompute
path. I did not run them.

**Vector mode in Topics.** `patterns/apps/topics/main.ts:380-398` offers search
by meaning. With no embedding binding in the server, that mode can only report
an error in a real deployment. This is inferred from the code.

### Labels

The served path implements the design.

- Statistics are kept per part. A part is a contribution class, plus filter
  values where they apply. A viewer's scores sum only the parts that viewer may
  read, so hidden rows change neither a score nor the time taken (SEARCH-12, 15,
  20).
- A strict search is refused when a row whose existence the viewer may know has
  a withheld searched field (SEARCH-13).
- Every score, the order, and each hit's existence carry the join of all counted
  classes (SEARCH-13).

### Measured figures

From `docs/history/development/performance/2026-12-22-watershed/mail.jsonl`,
revision `69c97ce59e`, client over loopback, median. "Floor" is hand-written
SQLite.

| Rows | Rare word | Common words | Floor, common words |
| --- | --- | --- | --- |
| 10,000 headers | 1.2 ms | 4.7 ms | 0.07 ms |
| 40,000 headers | 1.3 ms | 7.8 ms | 0.29 ms |
| 215,000 with bodies (7.3 KB mean) | 1.9 ms | 63.9 ms | 218.6 ms |
| 1,000,000 with bodies (revision `8cd540389f`) | 2.8 ms | 209 ms | 1,214 ms |

- **Event cost** at 215,000 rows: insert 12.6 ms, update by key 38.4 ms. An
  update re-indexes the row's whole text (SEARCH-16).
- **Bulk ingest** falls from 540 rows/s to 119 rows/s by 215,000 rows. At that
  rate cfs's 210,000 units take about 24 minutes (my estimate, from the average
  of 149 rows/s).
- **Disk** is 2.4 times the text with bodies. It is about 22 times for short
  header rows, against a ceiling of 5.
- **A maintained search recomputes at every commit that changes a readable
  part** (SEARCH-21). A held search box over a busy inbox runs again for each
  message, whether or not the message matches.

## 3. The gap

| Search needed | Possible today | Missing |
| --- | --- | --- |
| Every instance in a space | Only where one root pattern stores all the rows itself | Interface-relation search served, and a source for membership. READ-2 says a product must export a view of its instances from its root |
| Every space a person can read | No. A wish names one export of `home` or a space root and never searches (DATA-91, 92) | SEARCH-37 or a merge by rank, a list of the person's spaces, and a bound on how many spaces one query reads (open in spec 12) |
| Many patterns, different schemas | No. A loom's panels are typed as an empty interface (`patterns/system/loom/main.tsx`), so no field can be searched | A standard export. The interface relation has **one row per member**, so a mailbox of 100,000 messages in one instance needs a flattened form that no clause describes |
| Text, vectors, recency, relation to a person | Text only. An author can combine two bounded result lists in JavaScript | Embedding provider, served vector index, ranges in parts (open question), equality on a person (SEARCH-39) |
| By an agent with a ceiling | Strict search is refused as soon as one searched field is withheld | Indexed `skip`, and a ruling on labels (below) |
| Find an instance or verb that can do X | No. READ-9: "There is no catalog of tools apart from this". The harness reads `describe` per known address (`harness/fabric/src/catalog.rs`) and searches the documentation corpus and pattern index | Rows for exports: name, description, kind, effect class, instance |

**The label problem for agents.** Suppose a corpus holds public notes and one
class of private mail, and the agent may read both. Under SEARCH-13 every hit,
including a public note, carries the mail's class. The agent's context is then
restricted by what was counted rather than by what it read. Three ways out:

1. **Search only the classes under a ceiling chosen before the search.** The
   statistics come from those parts, so SEARCH-13 needs no change. This needs a
   way to state a ceiling on a read. I found none for `searchText`.
2. **Search class by class and merge by rank.** Each list carries its own class.
   The merged order still depends on every list, so an agent should consume the
   lists apart.
3. **Rule that the order may be shown at a lower label than the score.** The
   spec lists this as open. It would release information about hidden
   statistics, so it needs the CFC process.

I recommend the first. It is sound under the current rules and gives a
predictable result label.

## 4. Options

Code marked `INVENTED` does not exist. Everything else is in the language,
though parts are not served, as noted.

### (a) Every pattern exports a standard searchable view

```ts
// INVENTED: a shared type in the pattern library, not a language construct.
export interface Searchable {
  title: string;
  text: string;
  kind: string;
  at: number;
}

// Any pattern: return the fields beside its own exports.
return { ...exports, title: state.name, text: state.body, kind: "note", at: state.editedAt };

// The root pattern. This is existing syntax (compare survey/mixed-board).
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

There is precedent: `patterns/examples/summary-index-tester` reads
`Wish<Entry[], "space", "summaryIndex">`, and cfs indexes the `[FS]` text
projection of pattern panels.

### (b) A platform index per space from declared fields

```ts
// INVENTED: a declaration read by the platform, with many rows per instance.
return {
  ...exports,
  searchable: Searchable.from(messages, (m) => ({
    title: m.subject, text: m.body, kind: "mail", at: m.sentAt, ref: m,
  })),
};

// INVENTED: a fixed view of the space instance, extending READ-2.
const rows: Wish<SearchRow[], "space", "searchable">;
const hits = searchText(rows.filter((r) => r.kind === kind), query, {
  fields: (r) => [r.title, r.text],
});
```

The platform would keep each lineage's text index and sum statistics over them,
as SEARCH-42 does for unions. It would not copy text into one table.

### (c) A home pattern that merges spaces

```ts
// INVENTED: a wish per listed space. Today a wish reads home or this space.
const lists = spaces.map((s) => s.root.search(query).slice(0, 50));
// Reciprocal rank in plain JavaScript over bounded lists.
const merged = mergeByRank(lists, { k: 3 }).slice(0, 20);
```

XSPACE-8 issues the reads together and wakes parked spaces in parallel. A
recorded wake takes 29 to 50 ms.

### (d) An external index as a connector

```ts
// fetchJson exists. The service and its label handling do not. `encoded` is
// the escaped query; I found no encodeURIComponent in the compiler sources.
const hits = fetchJson<Hit[]>({
  url: query === "" ? undefined : `https://index.example/search?q=${encoded}`,
});
```

### Comparison

| | (a) Export and union | (b) Platform index | (c) Home merge | (d) External service |
| --- | --- | --- | --- | --- |
| Freshness | Same commit (VIEW-77) | Same commit | That of each space | Delayed; cfs uses nudges and a 15-minute pass |
| Broad change | Each changed member runs its plan once per changed field set. Changing the export of a common pattern rebuilds a row per instance | Index work in proportion to changed text. A reindex must be a bounded background build, which `exec_core/text.rs` already does for one lineage | None of its own | Re-export and re-embed |
| Labels | Correct per row and part | Correct per row and part | Each list keeps its space's label. Merging by rank shares no statistics | All rows must flow to the service's ceiling. The service's statistics cover everything, and the runtime cannot check its labels |
| Ranking | BM25 over one set; fields comparable because the type is shared | Same, over all rows | Approximate: rank only. A small space's first hit ranks beside a large one's | Best available: reranker, any model |
| Limits | One row per instance | Needs new clauses for many rows per instance | Spaces read per query unbounded today | A second copy of private text |
| Thin pattern | The root pattern is the search | A root pattern reads one view | The home pattern only merges | The pattern is a client |

## 5. Search as a trigger

Nothing in the runtime matches a new row against stored queries. cfs
approximates it: `near` takes a new message as the query and looks for wants,
items and artifacts close to it. That direction is the useful one, and the
pattern language can nearly express it:

```ts
interface Watch { id: string; words: string; active: boolean; }

// once and searchText exist. "covers" is INVENTED: every word of the
// indexed row occurs in the query text.
messages.map((message) => {
  const [match] = searchText(watches, message.text, {
    fields: (w) => [w.words],
    match: "covers",
  }).slice(0, 1);
  return once(consider, match && { message, watch: match.row });
});
```

- **What works now.** `once` is implemented (`compiler/src/types/calls.rs`,
  server tests). It sends at most one event per row and key, and needs no reader
  (LANG-136), so repeated edits do not trigger again. With `match: "any"` the
  search returns candidate watches, and the handler can test the rest. Watches
  number in the hundreds to thousands, so each search is small.
- **What fails at scale.** Each call site re-evaluates when `watches` changes,
  because the statistics change (SEARCH-21). Adding one watch reconsiders every
  message (inferred from the clause). A cursor or "new rows only" bound is
  needed; `for each occurrence` rules have it in the spec (VIEW-63 to 72), but I
  found no authored construct for a general rule.
- **What is missing.** (1) The `covers` match mode. (2) A match that does not
  depend on statistics, so a new watch does not invalidate old answers. (3)
  Equality conditions on a watch, such as person or kind. (4) Batching and a
  budget per watch before a model is called.
- **The platform mechanism.** The spec's open question on maintained searches
  proposes keeping the terms of held searches and looking up the tokens of each
  written row's old and new versions. SEARCH-16 already reads both versions. The
  same dictionary answers "which held searches could this row affect", so it
  would serve both wake-up and percolation. Between wakes, scores would use
  older statistics. LANG-2 has to say so, and the owner has to decide.
- **Semantic matching** (a message near a want in meaning) is `nearest(wants,
  embedding)` per new row. It needs one embedding per message, so cost belongs
  to the space's budget. A word or person condition first would reduce it.

## Recommendation

Build (a) and (b) as one feature, use (c) across spaces, and keep (d) only while
large stores such as msgvault stay outside the fabric and for reranking. Search
stays a thin pattern. The platform supplies the index, the membership and the
labels.

| Step | Clauses | Files | Kind |
| --- | --- | --- | --- |
| 1. Index a search over `filter` by `===`, `map`, union and `skip` | SEARCH-38, 39, 42; LABEL-40, 91 | `compiler/src/lower/view/list.rs`, `ir/src/plan/query.rs`, `exec/src/eval/query/postings.rs`, `server/src/exec_core/text.rs` | Finish existing clauses; the store supports equality parts, unions and `skip` |
| 2. Serve search over a collection of instances of different patterns | VIEW-77, 78, 85; SEARCH-14 | `exec/src/members/{interface,search}.rs`, `server/src/exec_core/{text,projection,provider}.rs` | Wire a tested library into the server |
| 3. The `Searchable` type, and a root search pattern | None | `patterns/system/` | Pattern work |
| 4. Many searchable rows per instance, and a fixed view of them in the space instance | New clause beside VIEW-77; extend READ-2 | `exec/src/space_instance/`, `store/src/search/` | New |
| 5. A ceiling on a search | New clause beside SEARCH-13 | `store/src/search/query.rs` (`Access`) | New; CFC specification first |
| 6. Exports as searchable rows, for finding tools | Extend READ-2 and READ-9 | `server/src/describe`, `harness/fabric/src/catalog.rs` | New, small once 4 exists |
| 7. Held-search term dictionary and `covers` | SEARCH-21 and LANG-2; new match mode | `exec/src/eval/invalidation.rs`, `store/src/search/index.rs`, `base/pattern-language/src/search.ts` | New; owner decides |
| 8. Embedding provider and served vector index | SEARCH-24 to 33; EFFECT-29, 53 | `server/src/launch/sinks.rs`, `server/src/connectors/`, `store/src/vectors/` | Finish; the owner chooses where the model runs |
| 9. Merge across spaces by rank, with a bound on spaces | Spec 12 open question; SEARCH-37 later | Home pattern | Mostly pattern work |

**The smallest useful extension is steps 1 to 3.** They give a person or an
agent one search over a loom's panels, whatever their patterns, with correct
labels and no new clause. Steps 4 and 7 are what the claims pipeline and the
wants engine need after that.

For step 8, run one embedding service per host, not one per instance. cfs's
memory figures above are the reason.

## Decisions for the owner

1. May an agent's search state a ceiling before it runs (step 5), or should the
   order be shown at a lower label than the score?
2. May a held search use statistics from an earlier position, so that it wakes
   only for rows that hold its words?
3. Where does the embedding model run, and who pays: the installer, the viewer
   or the space?
4. Which rows does a bounded search score: the last to enter the index, or the
   newest by a field the author names?

## Not checked

- Whether a served pattern that searches a collection of instances of different
  patterns is refused at compile time or evaluated slowly. I found no server use
  of the library, and did not try it.
- Any behavior by running it, including the two cfs patterns on the recompute
  path.
- The cost of the interface relation at tens of thousands of members with
  distinct plans. I found no measurement of it.
- Quality of BM25 without stemming on cfs's 100 recorded queries. That
  comparison should come before replacing the retrieval index.
