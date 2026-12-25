# Search

Module 15 of [the runtime](README.md). It says how a pattern
finds rows by the words in their text and by what their text means:
full-text search ranked by relevance, and nearest neighbors among embedding
vectors. Both are kept in the space's SQLite file, the first through
SQLite's FTS5 and the second through the sqlite-vec extension. Review it
with knowledge of search ranking, SQLite, and the embedding services.

## Scope

This module covers the functions an author calls to search, what each
returns, how the store indexes text and vectors, how a search is answered
for one viewer, how an embedding is requested and kept, and how the two
extensions are built into the core.

It leaves to other modules:

- the request, the outbox, the response relation, budgets, and payers that
  an embedding uses, to [Effects and agents](10-effects-and-agents.md);
- windows, demand, invalidation, and sharing across viewers, which a search
  result follows like any other view, to
  [Queries, views, and rules](07-queries-views-and-rules.md);
- every label decision, to [Labels and policy](08-labels-and-policy.md);
- the tables, the transaction, and retention, to
  [Store and commit](06-store-and-commit.md);
- the targets a search is held to, to
  [Targets and measurement](01-targets-and-measurement.md#search-targets).

## Design

Search is part of the engine (D21). A search is a derived value. It has a
meaning as plain JavaScript, given by a reference implementation in the
authoring package, and the store's indexes are a faster way to get the same
answer (LANG-2, VIEW-8). Nothing an
author writes names an index, a tokenizer setting, a candidate count, or an
extension (LANG-7).

### What an author writes

```tsx
// Shown for illustration only.
interface Recipe { name: string; method: string }

interface Input {
  recipes: PerSpace<Recipe[]>;
  query: PerSession<string>;
}

export default pattern((state: PatternState<Input>) => {
  const { recipes, query } = state;
  // By words: the recipes that hold every word of the query, best first.
  const byWords = searchText(recipes, query, {
    fields: (r) => [r.name, r.method],
    weights: [2, 1],
  }).slice(0, 20);

  // By meaning: the recipes whose method is closest to the query.
  const asked = embed({ sink: "embedder", text: query });
  const byMeaning = nearest(
    recipes,
    (r) => embed({ sink: "embedder", text: r.method }).result,
    asked.result,
  ).slice(0, 20);

  return {
    [UI]: (
      <section>
        <cf-input $value={query} />
        <ol>{byWords.map((hit) => <li>{hit.row.name}</li>)}</ol>
        <ol>{byMeaning.map((hit) => <li>{hit.row.name}</li>)}</ol>
      </section>
    ),
  };
});
```

`searchText`, `embed`, `nearest`, and the `Vector` type are added names.
JavaScript has nothing for either job: a relevance score needs statistics
over the whole collection, and a nearest-neighbor search over a large
collection needs an index to be affordable (LANG-1). The spellings are
placeholders that
[the language survey](02-pattern-language.md#the-language-survey) settles.

- **SEARCH-1.** `searchText(rows, query, options)` returns the rows that
  match the query, each as a record of the row, its score, and the spans
  that matched. The options are:

  | Option | Meaning | Default |
  | --- | --- | --- |
  | `fields` | A function from a row to a list of strings, each a stored field of the row or a string computed from that row alone | Required |
  | `weights` | One positive number per field | 1 for each field |
  | `match` | `"all"`: a row matches when each query term is in one of its fields. `"any"`: when one is. | `"all"` |
  | `prefix` | The last query term also matches every token that begins with it, for a search that runs as a person types | `false` |

- **SEARCH-2.** `nearest(rows, key, target, options)` returns the rows whose
  key is a vector, each as a record of the row and its distance from the
  target. A row whose key is `undefined`, such as a row whose embedding is
  pending or failed, is left out. A target that is `undefined` gives an
  empty result. The one option is the metric, `"cosine"` or `"euclidean"`,
  and the default is `"cosine"`.
- **SEARCH-3.** A text search is ordered by score, highest first, and a
  nearest search by distance, smallest first. Each then follows VIEW-2: the
  order the input had, and last the row identifier. Two evaluations over the
  same rows return the same sequence. A result's identity is its row's
  (DATA-41), so a list of results keeps each row's state through a change
  of order.
- **SEARCH-4.** A `slice` of either result is a window (LANG-48). Its cursor
  is the score or the distance, the position in the input, and the row
  identifier, and paging forward uses it (VIEW-16).
- **SEARCH-5.** Each function has a reference implementation in TypeScript
  in `base/pattern-language/`. What it returns over an array of the rows the
  viewer may read is the meaning (LANG-5). The engine returns the same rows,
  order, scores, distances, spans, labels, and refusals.
- **SEARCH-6.** A `Vector` holds 32-bit floating-point components. Its type
  names where it came from: `Vector<"embedder">` is a vector from that sink,
  and `toVector(numbers)` gives a `Vector<"numbers">` whose components are
  the numbers rounded to 32 bits. Comparing vectors of two types is a
  compile error. A vector is a value: it can be a stored field, a key, and
  an argument, and its components are not read by index. A component that
  is not finite is a fault where the vector is made. A vector value also
  holds its _origin_: for a vector from a sink, the digest of the model and
  the dimension the sink's binding names (SEARCH-30), and for one from
  `toVector`, its dimension. The type cannot name these, because a sink is
  bound after the pattern is compiled, and a vector stored in a field under
  one binding is still there under the next. Two vectors are compared only
  when their origins are equal (SEARCH-23).

### Tokens

- **SEARCH-7.** There is one tokenizer, in the operation library, built
  from the pinned Unicode data (CORE-90). It normalizes a text to NFD and
  applies full case folding. It then removes each combining mark that
  follows a letter of the Latin, Greek, or Cyrillic script, where a mark is
  an accent, so `résumé` and `resume` are one token. A mark of any other
  script is kept, because there it is often a vowel: without its marks a
  Hindi or a Thai word is another word. A token is then a maximal run of
  letters, numbers, and the marks that follow them, except that in a script
  written without spaces between words (Han, Hiragana, Katakana, Thai, Lao,
  Khmer, and Myanmar, as the tokenizer's table lists them) each letter,
  with the marks that follow it, is a token of its own. Every other
  character separates tokens. There is no stemming and no list of words
  left out.
- **SEARCH-8.** The tokenizer reports, for each token, its start and end in
  the original text in UTF-16 code units, which is how a JavaScript string
  is indexed (LANG-75). A span in a result is one such range in one field.
- **SEARCH-9.** The same tokenizer is used for the index, for the query, and
  by the reference implementation. The core registers it with FTS5 through
  FTS5's tokenizer interface, so the index holds no token that the
  tokenizer did not produce. The reference implementation and the operation
  library pass one shared file of vectors.
- **SEARCH-10.** A query has no syntax. It is tokenized like any text, and
  no character in it is an operator, a column filter, a quotation, or a
  wildcard. The store builds the FTS5 match expression from the tokens,
  each written as a quoted string with the header of a part (SEARCH-15),
  and never passes a person's text to FTS5 as an expression. A query with
  no tokens matches no row.

### Ranking

The score is BM25 summed over fields. For the rows `rows` holds as the
viewer reads them:

```text
N           the number of rows
len(r, f)   the number of tokens in field f of row r
avg(f)      the sum of len(r, f) over the rows, divided by N
tf(r, f, t) how many tokens of field f of row r are t, or with `prefix`
            and t the last term, begin with t
n(t)        the number of rows with tf(r, f, t) > 0 in some field f
idf(t)      ln(1 + (N - n(t) + 0.5) / (n(t) + 0.5))

score(r) = sum over the distinct query terms t, in query order, of
           idf(t) * sum over the fields f, in field order, of
             w(f) * tf * (k1 + 1) / (tf + k1 * (1 - b + b * len / avg(f)))

with k1 = 1.2 and b = 0.75
```

- **SEARCH-11.** The score is computed in 64-bit floating point, with the
  operation library's `ln` (CORE-93) and the sums in the order the formula
  states, so the engine, both builds, and the reference give the same bits.
  A field whose average length is zero adds nothing. The parameters are
  constants of the language and not options. With `prefix`, the query's
  last token is a term of its own, even where an earlier token equals it.
- **SEARCH-12.** The statistics `N`, `avg`, and `n` are those of the rows
  the viewer may read, as LANG-2 says. The store keeps them per part
  (SEARCH-15). A part's _contribution class_ is the row's existence label
  joined with the labels of the searched fields (VIEW-26), and a viewer's
  statistics are the sums over the parts the viewer may read (SEARCH-19).
  Each is a count or a sum, so the result equals the reference's. No count
  from a class the viewer may not read enters a score.
- **SEARCH-13.** Every row that the statistics count decides the score of
  every result, so the order and each score carry the join of the
  contribution classes of the counted rows, as an aggregate does (VIEW-28,
  LABEL-42), and each result row's existence label carries it (VIEW-4). A
  search is a row-set read: strict or `skip` as LABEL-39 to LABEL-43 say. A
  strict search over a collection in which a searched field of a row whose
  existence the viewer may know is withheld is refused.

### The text index

```sql
-- One text index: a collection, and the fields of one call site.
CREATE VIRTUAL TABLE search_7d10 USING fts5(
  f_1, f_2,               -- the searched fields, in call-site order
  content = '',           -- the index holds no copy of the text
  detail = 'full',        -- positions, so each token's count is known
  tokenize = 'core'       -- the tokenizer the core registers
);

-- FTS5 numbers rows. This maps a number to a row identifier.
CREATE TABLE search_rows (
  n INTEGER PRIMARY KEY, relation INTEGER NOT NULL, id BLOB NOT NULL,
  UNIQUE (relation, id)
);

-- A part: a contribution class, with the values of a filter's
-- comparisons where the search is over a filter (SEARCH-39).
CREATE TABLE search_parts (
  part INTEGER PRIMARY KEY, idx INTEGER NOT NULL, conf INTEGER NOT NULL,
  vals BLOB NOT NULL,       -- key-encoded, and empty where there is no filter
  UNIQUE (idx, conf, vals)
);

-- Row count and token count per part and field.
CREATE TABLE search_stats (
  part INTEGER NOT NULL, field INTEGER NOT NULL,
  n_rows INTEGER NOT NULL, n_tokens INTEGER NOT NULL,
  PRIMARY KEY (part, field)
) WITHOUT ROWID;
```

- **SEARCH-14.** The plan declares a text index for each call site of
  `searchText`, by its collection and its fields, as it declares any other
  index (STORE-6). An author declares none (LANG-7). The collection is a
  stored collection, a collection input, a kept collection (LANG-83), or
  the interface relation of a collection of instances (VIEW-77),
  and [Computed collections](#computed-collections) says which of these a
  search over a computed collection reads. A field computed from the row
  is held in a per-row derived relation (VIEW-19), and the index reads it
  there.
- **SEARCH-15.** Each token is stored qualified by its part. A _part_ is a
  contribution class, together with the values of a filter's comparisons
  where the search is over a filter (SEARCH-39), and `search_parts` numbers
  the parts. The store hands FTS5 each field's text after a fixed-length
  header that names the part, and the tokenizer reads the header and emits
  every token of that text with the part in front. The list of rows for a
  token in one part therefore holds only rows of that part, and a viewer's
  search reads the lists of the parts it may read (SEARCH-19) and no entry
  of any other (STORE-6).
- **SEARCH-16.** The text index, `search_rows`, and `search_stats` are
  written in the batch's transaction (STORE-26), from the rows the batch
  changed. The work is proportional to the tokens of the changed fields,
  and not to the size of the index. The entries of a changed or removed
  row are removed with FTS5's `delete` command, which takes the row's
  number and each field's text as it was. The store reads that text, and
  the part the row was in, before it overwrites the row. An undo (LIFE-18)
  writes the entries of the rows it changes in the same way.
- **SEARCH-17.** The text index is a function of the stored rows and is not
  logged. A test rebuilds it from the rows and compares, after every event
  of a generated sequence that includes a crash, a removal, an undo, and a
  plan upgrade (VIEW-22). A call site that a plan upgrade adds to a
  populated space has its index filled in bounded transactions off the
  commit path, so commits go on between them, and each holds the space for a
  bounded time. Until the index is complete, a search over at most 10,000
  rows runs on the recomputing evaluator (VIEW-23), which gives the same
  result, because SEARCH-46 scores every match there. A search over more rows
  is unavailable with the reason syncing (VIEW-79), and only the expressions
  that read it wait. The end of the build evaluates them again without a
  commit. A person's event whose handler searches such a list is answered
  `busy` and stores nothing. An event that nobody can send again, such as that
  of a rule, a call from another space or a connector's response, finishes the
  build first and is then evaluated once more. The space does nothing else
  meanwhile. A page in another space does not wait and reads the rows. An
  upgrade keeps the index of each call site that
  searches the same stored fields of the same relation in the same order,
  and fills no index for it, because an index's entries depend on nothing
  else in the plan. A weight, an option of the search, and the site's place
  in the plan are read at the search and may change. It keeps no index over a
  derived relation, whose rows also depend on the query that derives them.
  The store keeps only the indexes of the plan the instance ran until the
  upgrade, because that plan's commits wrote their entries. It fills an index again after a
  release that writes the rows into another schema, after a change of the
  index's format, and where the index lacks a row. A search that runs
  without an index, because the store gave up maintaining it, still does so
  after an upgrade that keeps its fields. A batch that changes rows and does
  not write their entries unpublishes, in its own transaction, every text
  index over the collections it changed. A recovery (LIFE-24) and a rewind
  (LIFE-87) are such batches, because they write every row of the space. The
  creation of an instance that has starting rows is one too. An unpublished
  index is filled again like a new one.
- **SEARCH-18.** The text index has FTS5's `secure-delete` option set, so
  the `delete` command of SEARCH-16 removes a row's entries from the
  index's pages. The index does not use FTS5's `contentless_delete`
  option. With it, a removal records only the row's number, and the row's
  entries stay in the file whether or not `secure-delete` is set. With the
  incremental vacuum of STORE-64, once retention has removed the last row
  version and the last log record that hold a value, no page of the
  database file holds a token of it.

### Answering a text search

- **SEARCH-19.** For one viewer, the store reads the lists of rows for the
  query's tokens in each part the viewer may read: each part whose class
  is readable and whose values, where it has any, are the search's
  (SEARCH-39). It reads them as a match of any of the tokens, so that
  `n(t)` is counted for each term, and the core drops the rows that
  `match: "all"` excludes.
  An auxiliary function the store registers with FTS5 returns each row's
  count of each token per field and the number of tokens in each field,
  which FTS5 keeps per row, and the core computes every score. SQL chooses
  rows and computes no score (STORE-5).
- **SEARCH-20.** The core scores every matching row of the parts it reads,
  up to the bound of SEARCH-46, and keeps the window by a heap. The work is
  proportional to the entries of the query's tokens in those parts, and
  does not grow with rows of other parts or with rows that hold none of the
  tokens. A method that scores fewer rows than SEARCH-46 states is admitted
  only with a test against this one. The index holds each token's position
  among its field's tokens and not its place in the text, so the core
  finds the spans of the window's rows by tokenizing their fields again
  (SEARCH-8), and those of no other row.
- **SEARCH-21.** A maintained text search is computed again when a commit
  changes the index in a part the view reads, because a change to the
  statistics changes every score. There is no incremental form (D11). A
  commit that writes no searched field and no row of the collection does
  not touch the view (VIEW-35). Viewers who read the same classes share one
  result ([sharing across viewers](07-queries-views-and-rules.md#sharing-across-viewers)).
- **SEARCH-22.** The plan's interface names each `searchText` call site
  with its collection and the cost of SEARCH-20, and the compiler reports
  it to the author (VIEW-11).

### Vectors

```sql
-- One table of a vector index: the key of one call site over a
-- collection, for the keys of one origin (SEARCH-6).
CREATE VIRTUAL TABLE vectors_2b81 USING vec0(
  part INTEGER PARTITION KEY,                   -- the part (SEARCH-15)
  v    FLOAT[768] DISTANCE_METRIC = cosine      -- the key, as stored
);
```

- **SEARCH-23.** Distances are defined in 64-bit floating point. Each
  component is widened from 32 bits. Every sum over components is kept as
  eight partial sums, component `i` added to partial `i % 8` in order, and
  the partials are then added as `((p0 + p1) + (p2 + p3)) + ((p4 + p5) +
  (p6 + p7))`. The order is fixed so that the result is the same in both
  builds and in the reference, and it has eight sums so that the scan can
  use the processor's vector instructions. No multiply is fused with an
  add. The cosine distance is `1 - dot(a, b) / (sqrt(dot(a, a)) *
  sqrt(dot(b, b)))`, and the Euclidean distance is the square root of the
  sum of squared differences. A vector whose norm is zero has no cosine
  distance, so its row is left out of a cosine search, and a zero target
  gives an empty result. A row whose vector's origin differs from the
  target's (SEARCH-6) is left out.
- **SEARCH-24.** The plan declares a vector index for each call site of
  `nearest`, by its collection, its key, and its metric, and SEARCH-14
  says which collections it may be over. The key is held in a per-row
  derived relation (VIEW-19). A `vec0` column of the sqlite-vec extension
  has one dimension, so the index is one `vec0` table for each origin its
  keys have (SEARCH-6), made when the first key of that origin is written
  and dropped when it holds none. A search reads the table of its target's
  origin. A row's number in the table is its number in `search_rows`, and
  its partition key is its part (SEARCH-15), whose contribution class is
  the row's existence label joined with the key's label. A key that
  SEARCH-23 leaves out of every search is not written. The index is
  written in the batch's transaction when a key changes, and SEARCH-17
  applies to it as to a text index. sqlite-vec does not change a row's
  partition key in place, so a row whose part changes is removed and
  written again.
- **SEARCH-25.** When the relation is loaded, its keys are in the memory
  image, and the core scans the keys of the parts the viewer may read
  (SEARCH-19) with the arithmetic of SEARCH-23. When it is not, sqlite-vec's
  search in each of those parts supplies candidates in its own 32-bit
  arithmetic. The core computes each candidate's distance again by
  SEARCH-23 and asks for more
  candidates until the next one's sqlite-vec distance exceeds the window's
  last distance by more than a bound on the difference between the two
  arithmetics. The bound is derived from the dimension, and the derivation
  is stated in the store's source. A sqlite-vec query has no cursor and
  returns at most 4,096 rows, so asking for more is a new query with a
  larger count, and where a part would need more than that, the store
  reads the part's vectors from the table and the core scans them. Either
  way the result is exact.
- **SEARCH-26.** A search is exact. There is no approximate index, whose
  result would depend on the order rows were added. The work of a search is
  proportional to the vectors in the parts the viewer may read times the
  dimension. The plan's interface names each `nearest` call site with that
  cost (VIEW-11).
- **SEARCH-27.** A maintained nearest window admits a new or changed row
  when its distance is below the window's last. A row that leaves the
  window is replaced by searching again, with no kept set of candidates
  (VIEW-15). A changed target searches again.
- **SEARCH-28.** A distance carries the labels of the row's key and of the
  target, and the window follows VIEW-4. A distance depends on no other row,
  so a nearest search has no statistics.
- **SEARCH-29.** Before the store removes a row from a vector index, it
  overwrites the row's vector with zeros, so the vector's bytes do not stay
  in a chunk of the table. SEARCH-18's guarantee about the file holds for
  vectors as for tokens.

### Embeddings

- **SEARCH-30.** `embed({ sink, text })` is a request from a derived value
  ([Effects and agents](10-effects-and-agents.md#requests-from-derived-values)).
  Its sink is declared repeatable, and its response type is
  `Vector<sink>`. The sink's binding names the model and the dimension, and
  both are part of the request's digest, so binding the sink to another
  model requests new embeddings and no vector from one model is compared
  with a vector from another.
- **SEARCH-31.** The per-row derived relation that holds a call site's keys
  is kept at every commit (VIEW-20), so it is a consumer of each row's
  embedding request (EFFECT-19). A row's embedding is therefore requested
  when the row's text is written and not when someone first searches. The
  requests of many rows are one firing (EFFECT-28), are coalesced
  (EFFECT-26), are within the call site's budget (EFFECT-29), and are
  charged to the configured payer (EFFECT-53). No viewer's demand fires
  these requests, so their payer is not a viewer. Until a row's response
  is `ok`, the row is left out of the search (SEARCH-2).
- **SEARCH-32.** The label of the text has to flow to the sink's ceiling
  (EFFECT-23). A row whose text does not is never sent, its embedding reads
  as an error that says so, and the row is left out. A vector carries the
  label of its request and the sink's response label
  ([sinks](10-effects-and-agents.md#sinks)). The query's embedding is a
  request in the viewer's label class, and a query typed in a
  `PerSession` field is kept in that person's partition (EFFECT-22).
- **SEARCH-33.** A response holds its vector once, in `blobs` when it is
  larger than STORE-76's threshold, and the vector index holds a copy, as
  any index holds its key. A 768-dimension vector is 3 KiB, so an embedded
  row costs about 6 KiB beyond its own fields.

### Computed collections

A search is often given a collection the query computes: the notes of one
room, each note with its title and body as one text, or one element per
tag of each note. What a search over such a collection reads depends on
what each element depends on.

```tsx
// Shown for illustration only.
interface Note { title: string; body: string; room: string; tags: string[] }

interface Input {
  notes: PerSpace<Note[]>;
  room: PerSession<string>;
  query: PerSession<string>;
}

export default pattern((state: PatternState<Input>) => {
  const { notes, room, query } = state;
  // A filter by equality with a parameter, and a map of each row alone:
  // the notes' index, read in the parts of this room.
  const inRoom = searchText(
    notes
      .filter((n) => n.room === room)
      .map((n) => ({ note: n, text: `${n.title}\n${n.body}` })),
    query,
    { fields: (e) => [e.text] },
  ).slice(0, 20);

  // One element per tag of each note. Kept, so that a search over it reads
  // an index of its own. Without the type it is computed at each search.
  const tags: Kept<{ tag: string; note: Note }[]> = notes.flatMap((n) =>
    n.tags.map((tag) => ({ tag, note: n }))
  );
  const byTag = searchText(tags, query, { fields: (t) => [t.tag] })
    .slice(0, 20);

  return { inRoom, byTag };
});
```

- **SEARCH-38.** A search over a `map` of a collection reads the index of
  the collection mapped when the map's function reads only the row it is
  given: no other row, no reference, not the viewer, and not the context.
  The compiler composes the function into the search's `fields` or `key`
  function, so the index holds `fields(f(row))`, and a chain of such maps
  composes the same way. Each element has its row's identity (DATA-41),
  and there is one element per row, so the statistics are those of the
  collection mapped. The result's elements are the mapped ones.
- **SEARCH-39.** A search over a `filter` of a collection reads the
  collection's index, divided into parts, when the predicate is a conjunction
  by `&&` of terms of two kinds: a term computed from the row alone, and a
  comparison by `===` of a value computed from the row alone with a parameter.
  A _parameter_ is a value that is the same for every row the filter tests,
  such as an input, a session-scope field, the viewer, or a field of one row
  the query looked up. A row is indexed only where its terms of the first kind
  are true, and its part is its contribution class with the values its
  comparisons compute. The class also joins the labels of the values the
  predicate reads, as the filtered row's existence label does (VIEW-4). A
  search for one viewer reads the parts whose values equal the parameters'
  (SEARCH-19). The statistics are sums over those parts, so each score equals
  the score over the filtered collection, and the work is that of SEARCH-20 and
  SEARCH-26 over those parts. A filter and a map compose in either order, with
  SEARCH-38.
  The predicate reads every row of the collection, so a strict search is
  refused where the viewer may not read a value that decided about a row
  outside the filter (SEARCH-13, LABEL-39). The store keeps the label classes
  of those values with the values they were compared with, and a search reads
  the classes that stand under its own. A term of the first kind that follows
  a comparison in the predicate is itself a comparison, with `true`. The
  terms then run in the order of the predicate, and a search reads and fails
  on the rows that the predicate reads. Where a function of a row fails, the
  store keeps that it failed, and a search whose earlier comparisons hold for
  such a row runs on the recomputing evaluator, which gives the failure. A
  mapped value that neither the search nor a filter reads is computed only
  for the rows that the filter admits. Because it can fail, the class of such
  a row also joins the labels of the values that the map reads.
- **SEARCH-40.** A search over any other computed collection reads an
  index only when the collection is kept (LANG-83). That includes a map
  whose function follows a reference or reads another collection, a filter
  whose predicate does either or compares with a parameter other than by
  `===`, a `flatMap`, a join, a group, a distinct, and a window. Over such
  a collection that is not kept, the search runs on the recomputing
  evaluator, and the compiler reports the call site with the reason and,
  where `Kept` would be accepted, says so (VIEW-11).
- **SEARCH-41.** A kept collection is a derived relation with one row per
  element (VIEW-19). A search over it reads an index declared over that
  relation, as over a stored collection, and the index is written in the
  batch's transaction from the relation's change (VIEW-20), so its work is
  proportional to the elements the batch changed. An element's identity is
  the one DATA-41 gives it, and its labels are those the recomputing
  evaluator gives it (VIEW-8). SEARCH-38 and SEARCH-39 apply to a map or a
  filter of a kept collection as to those of a stored one.
- **SEARCH-42.** A search over a union of collections whose searches would
  each read an index reads each one's index. A text search sums the
  inputs' statistics before any row is scored, as SEARCH-37 does for the
  collections of several spaces, and a nearest search merges the inputs'
  exact results.
- **SEARCH-43.** A text search reads the text index, `search_rows`,
  `search_stats`, and the rows of its window. It loads no relation
  (STORE-84) and reads the text of no row outside its window, so the
  memory it uses is its heap of scores and the window's rows, at any size
  of the collection and of its text. Its time is what SEARCH-20 states:
  proportional to the entries of the query's tokens. A query for words
  that few rows hold costs the same in a collection of a million rows as
  in one of a thousand. A query of which every word is in most rows scores
  no more rows than the bound of SEARCH-46, and reads each word's list once
  to count the rows that hold it (SEARCH-19). The plan's interface names
  that cost (SEARCH-22).
- **SEARCH-44.** A text search gives the rows its order puts first, up to
  a bound of the language that is proposed at 1,000 (D46). Its result
  holds no more rows than the bound, so the length of a result is not the
  number of rows that match, and a window ends at the bound. A pattern
  that needs a row past it narrows the query. The reference
  implementation (SEARCH-5) applies the same bound.
- **SEARCH-45.** The engine may leave a row unscored where the statistics
  show that it is not among the rows SEARCH-44 gives. The most a word `t`
  can add to a row's score is `idf(t)` times the sum over the fields of
  `w(f) * (k1 + 1)`. With `match: "any"`, a row that holds none of the
  query's rarer words scores at most the sum of that amount over the
  other words. Once as many rows as the bound that hold a rarer word
  score above that sum, no other row is among the best, and the lists of
  the other words are read only at the rows the rarer words name. With
  `match: "all"`, every result holds every word, and the lists are read by
  seeking from the entries of the rarest word. The rows and the scores are
  those that scoring every row of SEARCH-46 gives, bit for bit. Neither
  form bounds a query of which every word is in most rows. SEARCH-46 does.
- **SEARCH-46.** A text search scores a bounded number of the rows that
  match (D47). The bound is a constant of the language, proposed at
  10,000 rows. Where no more rows than the bound match in the parts the
  viewer reads, every match is scored, and the result is the best of the
  matches. Where more match, the rows scored are these, and the result is
  the best of the rows scored, which need not be the best of the matches:

  - With `match: "all"`, the matches that entered the text index last, up
    to the bound. The order is that of the rows' numbers in `search_rows`,
    and in a collection whose rows are only added it is the order in which
    they were added.
  - With `match: "any"`, every row that holds a word of the query that no
    more rows than the bound hold, and of the other matches those that
    entered the text index last, up to the bound. A row that holds a rare
    word of the query is therefore scored whatever its age, and the rows
    scored are at most the bound for each word of the query and the bound
    once more.

  A row's score is the one SEARCH-20 gives it: the statistics are those of
  the whole of the parts read (SEARCH-19), so a score does not depend on
  which rows are scored. The store finds the rows to score by reading the
  lists from their ends and reads the text of none of them. A row keeps
  its number while it is in the collection. A rebuild of an index
  (SEARCH-36) keeps `search_rows`, and the build of a new one (SEARCH-17)
  numbers the rows it finds in the order of their identifiers, so replay
  of the log gives every row the number it had. A build that commits go on
  beside (SEARCH-17) first reserves a number for each row of the
  collection, so a row that is added during the build has a higher number
  than all of them. A change to a row that has no number yet gives it none.
  A build that is interrupted keeps the reserved numbers for its next start.
  If rows were added in between, so that the numbers do not suffice, it
  reserves new ones for all rows without a number.
  Where a build ends without them, as one does that holds the space
  throughout, the rows that had no number get higher ones than the rows that
  were added since.
  Where a search reads
  several indexes, those of a union (SEARCH-42) or of several spaces
  (SEARCH-37), the rule applies to each, and the result is the best of
  the rows scored in all of them. The reference implementation (SEARCH-5)
  applies the same rule, with the position in the input as the row's
  number.

### The build

- **SEARCH-34.** FTS5 is compiled into the pinned SQLite. sqlite-vec is
  compiled from its pinned source into the same binary, and the store
  registers it, the tokenizer, and the auxiliary function on each
  connection it opens. Loading an extension from a file is compiled out.
  The versions of SQLite and of sqlite-vec are data versions of the build
  (CORE-113).
- **SEARCH-35.** Both extensions are in the server build only (STORE-69).
  The browser build has neither, and a search reaches a client as the rows
  of a window. A pending event does not change a search result: the hole
  keeps its confirmed value until the frame arrives (CLIENT-49).
- **SEARCH-36.** An index whose format version differs from the pinned
  extension's is rebuilt from the rows, as SEARCH-17 rebuilds a new one. A
  change to the tokenizer or to its Unicode tables raises the format version
  of the text index. A
  change of either pinned version runs the extension's own tests and this
  module's tests before it merges.

### Across spaces

- **SEARCH-37.** A search over collections of several spaces gives the
  reference's result over their union. A nearest search merges each
  space's exact result. A text search sums each space's statistics for the
  parts the viewer may read before any row is scored, so each space
  returns its statistics with its matching rows' counts
  ([Across spaces and servers](12-across-spaces-and-servers.md)).

## Failure modes this design rules out

No ledger records a search, so the failures below are the ones a search
design is known to risk, and the evidence column is empty.

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A relevance score counts rows the viewer may not read, so adding a hidden row changes what the viewer sees | SEARCH-12, SEARCH-15 | T-SEARCH-3 | None recorded |
| A search reads index entries of a class withheld from the viewer, and its time shows how many there are | SEARCH-15, SEARCH-20 | T-SEARCH-3, T-SEARCH-10 | None recorded |
| The index splits text one way and the query or the reference another, so a word that is there is not found | SEARCH-7, SEARCH-9 | T-SEARCH-1, T-SEARCH-2 | None recorded |
| A person's query is passed to FTS5 as an expression, so a quotation mark is an error and a column name reads another field | SEARCH-10 | T-SEARCH-4 | None recorded |
| The index drifts from the rows after a crash, an undo, a recovery, or an upgrade | SEARCH-16, SEARCH-17 | T-SEARCH-5 | None recorded |
| Removed text or a removed vector stays readable in the database file | SEARCH-18, SEARCH-29 | T-SEARCH-6 | None recorded |
| An approximate index returns different neighbors depending on the order rows were added, and no test can say which answer is right | SEARCH-26 | T-SEARCH-1 | None recorded |
| Two arithmetics rank two close vectors differently, so the server and the reference disagree at the edge of a window | SEARCH-23, SEARCH-25 | T-SEARCH-7 | None recorded |
| Vectors from two models are compared after a sink is bound to another model | SEARCH-6, SEARCH-30 | T-SEARCH-8 | None recorded |
| Embeddings are requested again each time a view opens, or only when someone searches | SEARCH-31, EFFECT-24 | T-SEARCH-9 | None recorded |
| A text is sent to an embedding service that may not receive it | SEARCH-32, EFFECT-23 | T-SEARCH-9 | None recorded |
| An extension is loaded from a file at run time | SEARCH-34 | T-SEARCH-12 | None recorded |
| A search over a mapped or filtered collection scans every row at each search, though the collection's index could answer it | SEARCH-38, SEARCH-39 | T-SEARCH-15, T-SEARCH-17 | None recorded |
| An author keeps a computed collection by writing a copy in a handler, and the copy drifts from the rows it came from | LANG-51, LANG-83, SEARCH-41 | T-SEARCH-16 | None recorded |
| A search loads the relation it searches, or reads the text of rows outside its window, so its memory grows with the collection | SEARCH-43, STORE-84 | T-SEARCH-18 | None recorded |
| A search scores every row that holds a frequent word where a rarer word decides the best rows, or returns a row past the bound | SEARCH-44, SEARCH-45 | T-SEARCH-19 | None recorded |

## Tests

- **T-SEARCH-1. Reference agreement.** For generated collections, label
  sets, queries, and options, and for viewers who may read different
  classes, both functions return what the reference implementation returns
  over the viewer's rows: rows, order, scores, distances, spans, labels, and
  refusals. The cases include an empty query, a query of one character, a
  prefix query, `match: "any"`, weights, empty fields, equal scores, a
  removed row, a row that moved in its collection, and keys of two
  dimensions in one collection.
- **T-SEARCH-2. Tokenizer vectors.** The operation library and the
  reference implementation pass one file of vectors that covers case
  folding that changes length, marks that are removed and marks that are
  kept, each script of SEARCH-7, characters outside the basic plane,
  unpaired surrogates, and spans in UTF-16 code units.
- **T-SEARCH-3. Hidden rows change nothing.** Two worlds differ only in
  rows of classes the viewer may not read, in any number and with any text.
  The viewer's results, scores, and labels are the same in both, and so
  are the counts of entries and rows read (the paired-worlds test,
  VERIFY-4 to VERIFY-6).
- **T-SEARCH-4. A query has no syntax.** Queries that hold quotation marks,
  asterisks, parentheses, a caret, `NEAR`, `AND`, `OR`, `NOT`, and a
  field's name followed by a colon return the reference's result, and no
  query produces an FTS5 error.
- **T-SEARCH-5. Indexes equal a rebuild.** After each event of a generated
  sequence that includes a crash, a removal, an undo, and a plan upgrade,
  each text index, its statistics, and each vector index equal a rebuild
  from the rows: every token's rows, and every row's vector.
  After a recovery and after a rewind no text index over a changed
  collection is published, and a search returns exactly the rows that match.
  A build that rows are added, changed and removed beside, and that stops
  and starts again in each of its phases, gives the entries of a build
  without them. A page of a list of more than 10,000 rows shows the reason
  syncing until the build ends, and then the result without another commit.
  A handler that searches it is answered `busy`, and its event is stored
  once after the build.
- **T-SEARCH-6. Nothing stays in the file.** A row is written with a
  distinctive token and a distinctive vector, changed to a second token
  and a second vector, and removed. Retention passes it, and the
  incremental vacuum and a checkpoint run. Neither the database file nor
  its write-ahead log holds the bytes of either token or of either
  vector.
- **T-SEARCH-7. Close vectors.** Vectors built so that 32-bit and 64-bit
  arithmetic rank them differently at the window's last place give the
  reference's order on the loaded path and through sqlite-vec. So does a
  window that starts past the 4,096 rows one sqlite-vec query returns.
- **T-SEARCH-8. Another model.** Binding the embedding sink to another
  model requests new embeddings. Until they arrive the rows are left out,
  and the connector's record shows no request was answered from the old
  model's vectors. A vector that a handler stored in a field under the old
  binding is left out of a search whose target comes from the new one.
- **T-SEARCH-9. Embeddings when rows are written.** Writing a batch of rows
  enqueues their requests in one firing and within the budget, with no
  viewer present. Changing a row's text requests again, and opening a view
  requests nothing. A row whose text is above the sink's ceiling reads as
  an error, is left out, and the connector records nothing for it.
- **T-SEARCH-10. Counts of work.** The entries read by a text search are
  the same when the withheld classes hold no rows and when they hold
  100,000. The vectors read by a nearest search are those of the readable
  classes. A commit to an unrelated relation computes no search again.
- **T-SEARCH-11. A pending event.** A pending event that adds a matching
  row leaves the search's hole at its confirmed value, and the row appears
  where the server placed it when the frame arrives.
- **T-SEARCH-12. The build.** In the server binary, `load_extension` is not
  a function, and the build states the versions of SQLite and of
  sqlite-vec.
- **T-SEARCH-13. Labels of a search.** A text search's scores carry the
  join of the counted classes, a strict search with a withheld searched
  field is refused, and a `skip` search writes its audit record.
- **T-SEARCH-14. Across spaces.** A text search and a nearest search over
  collections in two spaces return the reference's result over the union.
- **T-SEARCH-15. Computed collections.** For generated collections, a text
  search and a nearest search over a map, over a chain of maps and filters
  of each row alone, over a filter that compares a row's value with a
  session-scope parameter, and over a union return the reference's result
  after each event of a generated sequence. Changing the parameter changes
  the parts read and writes nothing, and the entries a search reads are
  those of the parts it may read.
- **T-SEARCH-16. Kept collections.** A kept `flatMap` of each note's tags
  and a kept join of notes with their rooms are searched by text and by
  nearest. After each event of a generated sequence that includes a crash,
  an undo, and a plan upgrade, each kept relation and its indexes equal a
  rebuild from the rows, and each search returns the reference's result.
- **T-SEARCH-17. What the compiler reports.** A search over a filter by a
  range of a session-scope parameter, and one over a `flatMap` that is not
  kept, are each reported as a recompute with its reason, and the second
  report says that `Kept` would be accepted. A search over a map or over a
  filter by equality is not reported.

- **T-SEARCH-18. Search without loading.** A text search over a collection
  of 1,000,000 rows with 10 GB of text loads no relation, reads the text
  of its window's rows and of no other, and stays within the space's
  memory budget. A search for a token one row holds reads the same number
  of index pages at 1,000 rows and at 1,000,000.
- **T-SEARCH-19. The best rows.** A search whose query matches more rows
  than the bound of SEARCH-44 gives the bound's count of rows, a window
  past them is empty, and the reference gives the same rows. For
  generated queries with `match: "any"` and with `match: "all"`, over a
  collection in which some words are in most rows and some in few, the
  engine's rows and scores equal the reference's bit for bit, and the
  engine scores the rows that hold one of the rarer words and no other
  row. A variant that takes a word's most possible contribution to be
  lower than SEARCH-45 states makes it fail.
- **T-SEARCH-20. A bounded number of rows scored.** In a collection where
  three words are each in most of 100,000 rows, a search for the three with
  `match: "all"` scores the bound's count of rows and no more, by count,
  and its rows and scores equal the reference's bit for bit. So do those of
  a search with `match: "any"` for one of those words and a word that ten
  rows hold, of which five entered the index first, and its result holds
  those five. A search whose matches number one fewer than the bound
  scores every match. After a row that matches is added, the next search
  scores it and leaves out the row that entered the index earliest among
  those scored before. A variant that takes the first rows of the index in
  place of the last makes it fail.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) lists the added names, the
  `Vector` type, and the `Kept` type that keeps a computed collection.
- [Compiler and plan](03-compiler-and-plan.md) lowers each call site to a
  window over a text index or a vector index, declares the index, and names
  the call site's cost in the plan's interface.
- [Core execution](04-core-execution.md) holds the tokenizer and the
  distance arithmetic in the operation library.
- [Store and commit](06-store-and-commit.md) holds the tables, writes them
  in the batch's transaction, and applies retention.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines the
  window, the contribution class, invalidation, sharing, and kept derived
  relations.
- [Labels and policy](08-labels-and-policy.md) decides the labels of
  scores, distances, and embeddings, and the modes of a row-set read.
- [Client and rendering](09-client-and-rendering.md) shows a search's
  window and does not predict it.
- [Effects and agents](10-effects-and-agents.md) issues embedding requests
  and keeps their responses.
- [Across spaces and servers](12-across-spaces-and-servers.md) carries a
  search's statistics and rows between spaces.

## Rulings needed

This module states no rule of its own. It depends on the row "a request
issued by a derived value" in
[Rulings needed](08-labels-and-policy.md#rulings-needed), for embeddings,
which the owner has ruled.

## Open questions

- **Words in other languages.** There is no stemming, so "baking" does not
  find "bake". Whether a field can declare a language whose stemmer the
  tokenizer applies, and how the reference implementation would match it,
  is not decided.
- **Scripts written without spaces.** One token per character finds every
  word but ranks loosely. Pairs of characters, or a dictionary, are the
  alternatives.
- **Marks in Hebrew and Arabic.** SEARCH-7 keeps the marks of every
  script but Latin, Greek, and Cyrillic. The vowel points of Hebrew and
  Arabic are optional in writing, so a pointed word does not find the
  same word written without points. Removing them is a row of the
  tokenizer's table that is not decided.
- **Collections larger than an exact search allows.** SEARCH-26 has no
  approximate index. An approximate index would need a definition of its
  result that the recomputation test can check, or a declared tolerance
  that the reference understands.
- **Ranges.** SEARCH-39 gives parts to comparisons by `===` alone. A
  filter by a range of a parameter, such as the notes newer than a chosen
  date, is computed at each search, because no table holds a token's counts
  over a range of values. Counts kept per value in an ordered table would
  let a range's statistics be summed, at the cost of a read per value in
  the range.
- **Counting the rows that hold a word.** A score needs `n(t)`, the number
  of rows in the parts read that hold the word, and SEARCH-19 counts it by
  reading the word's list. SEARCH-46 bounds the rows scored and not that
  count, so a search for words that most rows hold still reads lists whose
  length grows with the collection, and its floor in hand-written SQLite
  grows with them. Keeping the count for each word and part would make
  that search independent of the collection's size, at the cost of one
  counter written for each distinct word of each row an event changes.
  Whether the store keeps it is not decided.
- **Which matches are scored.** SEARCH-46 scores the matches that entered
  the text index last, because the index lists a word's rows in that order
  and gives no other without reading the whole list. In a collection that a
  connector fills from the newest record back to the oldest, those are the
  oldest records. Whether a call site may name another order, which would
  cost an index of its own, is not decided.
- **The cost of a maintained text search.** SEARCH-21 computes a text
  search again at each commit that changes a readable class. Whether
  statistics may be taken at a coarser position, such as once per time
  bucket, changes what the search means, and LANG-2 would have to say so.
  A second candidate is a rule one production backend uses
  ([Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md#5-wake-a-text-search-only-for-a-write-that-holds-one-of-its-terms)):
  a held search is computed again only at a commit that writes a row
  whose indexed text, as it was before the commit or as it is after,
  holds one of the search's terms, or under `prefix` a token that begins
  with its last term, in a part the view reads. Both versions are tested,
  so a write that removes the last matching word from a row wakes the
  search, and so does the removal of the row. SEARCH-16 already reads the
  text as it was in order to remove the row's entries. The store would
  keep the terms of held searches and look the tokens of both versions up
  in them. Between such commits the held scores use statistics from an
  earlier position, so the order of the held rows can differ from a fresh
  search's, and the rows themselves cannot, because a row enters or leaves
  the matches only by a write that holds a term before or after. A row
  that holds a term and is edited one character at a time wakes the search
  at every commit of the edit, whatever word is edited, because the row
  holds the term in both versions. A narrower rule wakes a search only
  when the number of times a row holds one of its terms changes. It leaves
  out the change of the row's length, which is also in the score, and so
  lets one row's score, and not only the statistics, lag. Either rule
  changes what a search means and needs the same statement in LANG-2.
- **The label of a score.** SEARCH-13 gives a score the join of every
  counted row. Whether a pattern may show the order without the score, at a
  lower label, would need a ruling.
- **Ranking by words and by meaning together.** An author can combine the
  two results in plain JavaScript, for example by reciprocal rank. Whether
  that form needs a window of its own is not decided.
- **A text search across servers.** SEARCH-37 needs every space's
  statistics before any row is scored, which is a second round trip unless
  each space returns its counts for every matching row at once.
- **Where the embedding model runs.** A model in the server's process sends
  no text outside it. A connector to a service is simpler. The choice is
  the owner's.
- **What sqlite-vec is for.** sqlite-vec has not reached version 1.0, and its
  documentation advises against partitions of fewer than about a hundred
  vectors, which many small contribution classes, or a filter by a value with
  many values, would make. Its search of a `vec0` table is itself a scan of
  each partition read, so what it saves is loading the vectors into the memory
  image, and not the scan. The default is to use sqlite-vec. If the floor of
  M0 at 1,000 classes misses, or shows no gain over reading the vectors from
  an ordinary table, the miss is reported to the owner with its counts and
  looked into. Nothing falls back by itself to an ordinary table, which
  SEARCH-25 defines and which stays the alternative the owner can choose.
- **Storing a vector twice.** SEARCH-33 keeps a vector in the response and
  in the index. Whether the response can refer to the index's copy is not
  decided.
