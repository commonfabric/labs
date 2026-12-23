---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Which broad pipelines the pattern language could express on 2026-12-22, with measured limits."
---

# What the pattern language can express today, for pipelines over broad inputs

Research on 2026-12-22, labs worktree at HEAD c0eef4fdc2. Paths are relative to
`runtime/core/` unless they start with another directory. `cfs:` is the CFS
`row-runtime` worktree (HEAD 3171f5f593).

**How the claims are marked.** "Compiled" and "ran" mean I did it, with
throwaway tests and existing `cf` binaries. **Neither binary was built from
HEAD**, and I built nothing:

- *Release*, built Dec 20 in a worktree based on `4a050b9ca9`, which is in HEAD,
  with session changes on top (inferred from file dates and the reflog). Main
  has changed the compiler and engine a lot since. Used for the cluster merges,
  the reference lookups, the query sizes from 12,600 to 60,000 rows, and all
  timings.
- *Debug*, at `0590da1fdb`, the tip of `codex/4786-integration`. **That branch
  is not in HEAD.** Its compiler differs from HEAD by about 1,100 changed lines.
  Used for most compile-or-refuse checks, for pattern (c), for the shape (a)
  limits, and for query sizes up to 10,000 and at 70,000 rows.

Pattern (a) passed its test on both. Recheck an exact error or limit on a HEAD
build before you rely on it. File and line references were read at HEAD.

Row limits come from `cf test`, which runs in process with a fixed 1,048,576
fuel. The server gives a handler 1,000,000 plus 2 per payload byte, and a rule
1,000,000. I did not run the server, so every statement about it is from reading
code.

## Conclusion

1. **Nothing is maintained incrementally.** The compiler marks every query as
   recompute. Counts, joins, groups and distinct values are functions over
   arrays. The incremental forms of module 07 are specified, partly present in
   the engine, and unreachable from source. `Kept<T>` compiles and changes
   nothing: the plan hash is the same with and without it.
2. **Indexed windows and lookups do scale, and handlers can use them.** The
   language is good at work done inside the event that brings the data. It is
   weak at work that should follow later.
3. **A `once` query over a collection stops working at about 13,000 short
   rows.** A plain `map` ran at 12,600 rows and was refused at 14,400. On the
   server that refusal is silent: the rule does not fire and nothing is recorded
   (`server/src/directory/application/event/issues.rs:418-434`).
4. **`generateObject` cannot be a pipeline step.** It may not appear in a
   `.map`, may not read the fields of stored rows, runs only while somebody
   looks, and its answer may not feed `once`. `agent` has none of these limits,
   but each call is a harness run.
5. **All three shapes of section 4 can be written today, with the state kept in
   rows.** (a) and (c) stamp rows in a handler and issue by equality on the
   stamp. (b) merges clusters inside the handler. Their tests pass, but the
   tests send the `once` events by hand, because `cf test` does not. (a) and (c)
   still lack a clock, a budget held by the engine, and a scan that costs less
   than the collection.
6. **Compile time is not an obstacle to programs written by a model.** Compile
   takes 14 to 33 ms. The obstacles are the diagnostics and the absence of a run
   without an install.

## 1. Which forms work

### Handlers

| Form | Verdict | Message, or what to write |
|---|---|---|
| `s.count = s.count + 1`, `row.field = v` | ran | |
| Write a scalar, then read it from state inside a later loop | refused | `[PLAN-7] invalid executable: Invalid(InvalidReferenceOrigin)`. Keep the value in a local `const` |
| `s.rows.push({ ... })` with an inline literal | ran | |
| `const r = { ... }; s.rows.push(r)` | refused | `Record is not assignable to Row` |
| Two pushes of the same shape to one collection in one handler | refused | `[PLAN-12] indistinguishable allocation sites`. Compute a list, then push in one loop |
| Reference to the row just pushed: `s.rows.at(-1)` | ran | Reads the collection each time. 484 pushes in one event were refused with `ValueBytes, 33554432` |
| The same by outside id: `s.rows.find((r) => r.id === id)` | ran at 20,000 rows | **Only if `id` is a local `const`.** See below |
| `rows[0]` | refused | `use at() for a possibly absent array element` |
| `for (const x of list)`, `let`, `if`, early `return` | ran | |
| `for (;;)`, `while`, `continue` | refused | `unsupported statement, use const, if, a call or a state assignment` |
| Recursion | refused | `[PLAN-35] use a bounded, acyclic helper graph`. PLAN-44 says it is permitted |
| `...(cond ? [] : s.rows.filter(...))` | refused | `missing checked expression type` |
| Reading a row after `remove(row)` | refused at run time | class `not-found` |
| `searchText(s.rows, text, options).slice(0, n)` | ran | 200 records with 20 texts passed. 2,000 records passed with 1 text and ran out of fuel with 5 |

**The index rule for handler lookups**
(`compiler/src/lower/iteration.rs:619-760`). `find` and `filter` use an index
only if the callback is a conjunction of `row.column === value`. Each column
must be a required boolean, number, string, enum or date. Each value must be a
literal, a local, or a field of a local record. Anything else reads the whole
collection. At 20,328 rows:

| Lookup | Result |
|---|---|
| `const id = e.id; s.claims.find((c) => c.id === id)` | ran |
| `s.claims.find((c) => c.id === e.id)` | refused, fuel |
| `({ id }, s) => s.claims.find((c) => c.id === id)` | refused, fuel |
| `s.claims.filter((c) => c.cluster === other.number)`, `other` a stored row | refused, fuel |
| `s.keys.filter((k) => k.claim === claim)`, a reference column | refused, fuel. Ran at 5,808 rows |

Nothing warns the author, and shipped patterns use the slow forms too.

### Requests and issued events

| Form | `once` | `agent` | `generateObject`, `generateText` |
|---|---|---|---|
| Top level of the pattern body | compiled | compiled | compiled |
| Inside `rows.map(...)` | compiled | compiled | refused: `[PLAN-61] declare demand at the top level of the pattern` |
| Inside `rows.filter().toSorted().slice(0, n).map(...)` | compiled | compiled | refused |
| Inside `.flatMap` | not checked | not checked | not checked |
| Held back with `cond ? value : undefined` | compiled | compiled | compiled (`prompt: undefined`) |
| Two nested conditions in the argument | refused: `use undefined to hold an event`. Write two calls | not checked | not checked |
| Reads fields of stored rows | yes | yes | refused: `Invalid(UndeclaredQueryInput)`. A stored scalar and `.length` are accepted |
| Its result feeds a `once` | yes, by LANG-136 | compiled | refused: `[LANG-136] An issue cannot read session or presence fields`. The message is misleading |
| In a handler | refused | refused, by LANG-137 | refused: `declare a demand request in the pattern body` |
| Runs when nobody is looking | yes | yes | no (EFFECT-19) |

- The verb given to `once` must also be an output of the pattern. Without that
  the compiler says only `Invalid(InvalidRule)`.
- The shipped workaround for rows in a prompt is to copy the text into a stored
  string in a handler first (`patterns/apps/smart-rubric/extraction.ts`).
- `once(dialog.addMessage, ...)` on an `llmDialog` compiled. It gives a model
  turn without demand, one conversation per pattern body. I did not run it.
- A child instance per row can hold its own `generateObject`. The child must
  export `[UI]`, or the compiler says `[PLAN-14] missing interface
  implementation`. In `cf test` the second creation then failed with `Provider
  query failed`. Behavior on the server: not checked.

### Search, and lists of other instances

- `searchText` over a stored collection compiled at the top level of a pattern
  and ran in a handler. Inside `.map` it is refused: `[PLAN-35] cannot capture
  's' here because it is not a scalar literal`. So "for each want, search the
  messages" cannot be one view. "For each message, search the wants" works in a
  handler.
- `searchText` over a computed list: **not checked**. The clauses are SEARCH-38
  to 42. SEARCH-41 rests on `Kept`, which does nothing.
- `embed` for each row is accepted as the key of `nearest`
  (`patterns/apps/topics/main.ts:386-398`).
- **A list of rows through an `InstanceRef`: reported as failing, and
  implemented on an unmerged branch.** I did not test it. Report
  [03](03-harness-tools-cfc.md), on a build of Dec 21 whose commit is unknown,
  found that it compiles and then fails with `Mismatched instance`, and that a
  list exported as one computed array works. The branch `codex/4786-integration`
  has "Read live instance arrays through named projections and ordered windows"
  (`894fbbebcb`) and "Call parameterized provider queries through instance
  references" (`5a6c2800f4`). Its guide says `state.board.activity.slice(0, 3)`
  reads the provider's keyed rows, that a literal `slice` after one string
  equality can run at the provider, and that the provider may still scan. The
  provider has to export records, such as `items.map((i) => ({ title: i.title
  }))`, and be recompiled. Its plan is in
  `docs/history/plans/live-instance-composition.md` on that branch.

## 2. Where size limits bite

Rows are short, about 100 bytes. "Runs" and "refused" are the nearest sizes
tried, and sizes of 20,000 and more are rounded by up to 1%. **The author sees
only `query refused: Limit`.** It names no limit. A handler refusal does: `Limit
{ limit: Fuel, value: 1048576 }`.

| Query, one collection of N rows | Runs | Refused |
|---|---|---|
| `rows.map((r) => ({ event: r.done ? undefined : { ... } }))`, the shape of a `once` query | 12,600 | 14,400 |
| `rows.filter((r) => r.done === false)`, no matches | 40,000 | 60,000 |
| `rows.filter((r) => !r.done).toSorted(...).slice(0, 5)`, no matches | 20,000 | 40,000 |
| `rows.length` | 10,000 | 70,000 |
| **One** left row joined to N rows with `flatMap` and `filter` on equality | 4,000 | 6,000 |
| 200 wants tested with `includes` against M messages, as a view | M = 12 | M = 15 |

- The join refusal fits the limit of 4,096 elements for one array
  (`oplib/src/collections/mod.rs:57`), but the message does not confirm it. I
  did not measure a join with many left rows.
- An unindexed read stops at 65,536 rows (`exec/src/eval/types.rs:7`).
- These are full evaluations. The server answers subscribed windows from SQLite
  indexes. Recorded at 1,000,000 messages, server medians after a write: newest
  50 in 3.0 ms, newest per conversation 3.5 ms, rows with one key 0.8 ms, a
  common three-word search 198 ms (`workloads/mail/README.md`). `once` queries
  do not take that path.

Handler work, for one event:

| Work | Runs | Refused |
|---|---|---|
| 200 wants, each tested with `includes` against M messages | M = 12 | M = 14 |
| 8,000 wants looked up by word, 100 messages | yes | |
| Merge two clusters by relabeling, among 8,100 rows | 2,025 + 2,025 | |
| Create N claims, each with a lookup by id and one key row | 2,025 | 3,600, fuel |

**The same test done by key instead of by scan handles several hundred times
more pairs in one event.**

### What is incremental

| Operation | Today | Specified |
|---|---|---|
| Filter by equality; sort with `slice` | Index seek for a subscribed window | VIEW-14 |
| First row of each group, `[...new Set(rows.map(k))].map(...)` | Index walk, recognized shape | VIEW-88, 89 |
| Count, sum, `some`, `every`, group, distinct | Recomputed over the array | VIEW-19 to 30 |
| Join, self-join | Nested evaluation. `Operator::Join` is never emitted by `compiler/src/lower` | VIEW-55 table |
| Transitive closure, union-find | None. No recursion and no loop to a fixed point | "Recompute for the roots a change can reach" |
| Text search | Index; computed again when a commit touches it | SEARCH-21 |

A subscribed view is evaluated again when any relation it reads changes. The
server registers whole inputs (`server/src/exec_core/projection.rs:795`), not
the key ranges of VIEW-35. If the output is equal, the subscriber is sent
nothing (VIEW-50, clause only). The evaluation has been paid for by then.

## 3. An "owed work" view

*Rows whose current state has no matching result row.*

**As a join: not advisable.** The form is `items.filter((i) => !results.some((r)
=> ...))`. Report [03](03-harness-tools-cfc.md) compiled an anti-join of this
shape through an instance reference. I did not compile it over two stored
relations. Two findings bound it: one left row against more than 4,000 to 6,000
right rows is refused, and 2,400 to 3,000 text comparisons exhaust the fuel. A
few thousand rows on each side should therefore be expected to fail.

**As a stamp: works.** Keep the state's version and the served version on the
row itself, and set a boolean when they differ. `rows.filter((r) => r.owed ===
true)` ran at 40,000 rows. This needs every writer to go through verbs that set
the flag, which holds inside one instance. It does not hold where the evidence
is in another pattern's rows.

**Cost for each commit on the server, from code:**

1. Every applied event on an instance with any `once` or `agent` stages a scan,
   whichever relation it wrote (`issues.rs:53`).
2. The scan loads **every relation of the instance**
   (`application/compose.rs:918-926` passes `None`; `application/mod.rs:676`
   says what that means) and evaluates the whole query of every rule.
3. It repeats after each pass that fired something, up to 32 passes, and each
   firing is its own commit.

So the cost is the size of the instance, for each commit, even when nothing is
owed. **Keep `once` and `agent` out of any instance that holds a message
store.** Put them in a small instance that receives candidates.

## 4. The three shapes

### (a) New messages against standing wants

As one view this fails at 12 to 15 messages. The form below compiled, and its
test passes. The cheap test runs in the importer's event. A handler closes a
batch, so messages that arrive during a run wait for the next one. Without that
step the key of `agent` would change with each arrival and start another run.

```ts
// Tested. Want, Message, Candidate { id, want, message, batch, bears } and
// State { wants, messages, candidates, lastCandidate, batch, settled } precede it.
/** The importer's verb. The cheap test runs in the event that brings the messages. */
const ingest = handler<{ source: string; texts: string[] }, State>(
  ({ source, texts }, s, { time }) => {
    let last = s.lastCandidate;
    for (const text of texts) {
      s.messages.push({ source, text, at: time });
      const message = s.messages.at(-1);
      if (message === undefined) throw new Error("The message is missing.");
      const hits = searchText(s.wants, text, {
        fields: (w) => [w.query],
        match: "any",
      }).slice(0, 5);
      for (const hit of hits) {
        if (hit.row.open) {
          last += 1;
          s.candidates.push({
            id: `c${last}`,
            want: hit.row,
            message,
            batch: 0,
          });
        }
      }
    }
    s.lastCandidate = last;
  },
);

/** Closes a batch, so messages that arrive during a run wait for the next one. */
const cut = handler<{ after: number }, State>(({ after }, s) => {
  if (s.batch !== after || s.settled !== after) return;
  const batch = after + 1;
  s.batch = batch;
  for (const c of s.candidates.filter((r) => r.batch === 0).slice(0, 20)) {
    c.batch = batch;
  }
});

const settle = handler<{ batch: number; bearing: string[] }, State>(
  (e, s) => {
    const batch = e.batch;
    if (s.batch !== batch || s.settled === batch) return;
    for (const c of s.candidates.filter((r) => r.batch === batch)) {
      c.bears = e.bearing.includes(c.id);
    }
    s.settled = batch;
  },
);

export default pattern((s: PatternState<State>) => {
  const next = cut(s);
  const done = settle(s);
  const waiting = s.candidates.filter((c) => c.batch === 0).slice(0, 1);
  const cutting = once(
    next,
    waiting.length > 0 && s.batch === s.settled ? { after: s.batch } : undefined,
    s.batch,
  );
  const current = s.candidates.filter((c) => c.batch === s.batch);
  const lines = current.map((c) =>
    c.id + " | " + c.want.title + " | " + c.message.text
  ).join("\n");
  const run = agent<Verdicts>(
    s.batch > s.settled
      ? {
        prompt: [
          "Each line is an id, a want and a message. List the ids whose message bears on the want.",
          lines,
        ],
        tools: [],
        key: s.batch,
      }
      : undefined,
  );
  const saved = once(
    done,
    run.result === undefined
      ? undefined
      : { batch: s.batch, bearing: run.result.bearing },
    s.batch,
  );
  return {
    addWant: addWant(s),
    ingest: ingest(s),
    cut: next,
    settle: done,
    waiting: waiting.length > 0,
    running: run.pending,
    error: run.error,
    cutting: cutting.pending,
    saved: saved.pending,
    matches: s.candidates.filter((c) => c.bears).map((c) => ({
      title: c.want.title,
      text: c.message.text,
    })),
  };
});
```

- `s.messages.at(-1)` is as tested, on a small store. For a large one, use the
  lookup by id shown in (b).
- **Over-triggering:** `cutting` is evaluated on every event of the instance.
- **A stuck batch:** if the run fails, nothing settles it. Add a second `once`
  on `run.error`, as in (c).
- **Missing:** a quiet period before a batch closes, a small-model call that
  needs no harness run, and more than one batch at a time.

### (b) Clusters of claims

As a view, connected components cannot be written. Kept as state, one event can
merge two clusters of 500, and of 2,025, by the measurement above.

```ts
// Tested. Claim { id, source, name, cluster, at }, BlockingKey { value, claim },
// Cluster { number, size }.
/** Joins the claim to every cluster that shares a key, relabeling the smaller clusters. */
const add = handler<{ id: string; source: string; name: string; keys: string[] }, State>(
  (e, s, { time }) => {
    // A lookup uses an index only when it compares a column with a local value.
    const id = e.id;
    const numbers = [
      ...new Set(
        e.keys.flatMap((value) =>
          s.keys.filter((k) => k.value === value).map((k) => k.claim.cluster)
        ),
      ),
    ];
    const touched = numbers
      .flatMap((n) => s.clusters.filter((k) => k.number === n))
      .toSorted((a, b) => b.size - a.size);
    const fresh = s.lastCluster + 1;
    const keep = touched.at(0)?.number ?? fresh;
    const moved = touched.slice(1).reduce((n, k) => n + k.size, 0);
    if (touched.length === 0) {
      s.lastCluster = fresh;
      s.clusters.push({ number: fresh, size: 0 });
    }
    s.claims.push({ id, source: e.source, name: e.name, cluster: keep, at: time });
    const claim = s.claims.find((c) => c.id === id);
    if (claim === undefined) throw new Error("The claim is missing.");
    for (const value of e.keys) s.keys.push({ value, claim });
    const kept = s.clusters.find((k) => k.number === keep);
    if (kept !== undefined) kept.size += 1 + moved;
    // Relabel last: a lookup by key after many updates reads the whole relation.
    for (const other of touched.slice(1)) {
      const from = other.number;
      for (const c of s.claims.filter((r) => r.cluster === from)) c.cluster = keep;
      s.clusters.remove(other);
    }
  },
);
```

- Keys such as `email:...` and `tel:...` are rows, so one lookup serves every
  kind of key. `keys: string[]` as a column could not be indexed.
- **Splitting is the hard part.** Removing a claim needs the component computed
  again. With no loop or recursion, that is a chain of events, one step each.
- "Similar name" gives candidate pairs, not a merge. Write the pairs as rows and
  decide them as in (a).
- One claim linked to a very common key (a shared office phone) touches every
  row of that key. Cap the size of a key's group in the handler.

### (c) Review again when evidence changes

At most hourly, highest value first, within a daily budget. A handler applies
all three in one transaction.

```ts
// Tested. Claim { text, value, dirty, notBefore, review, open, verdict },
// Meter { day, used }. `touch` sets dirty; `settle` closes a review.
/** Sent on a schedule from outside. Applies the interval, the order and the daily budget. */
const pick = handler<void, State>((_, s, { time, utcDay }) => {
  const today = utcDay;
  const meter = s.meters.find((m) => m.day === today);
  const used = meter === undefined ? 0 : meter.used;
  const due = s.claims
    .filter((c) => c.dirty === true && c.open === false && c.notBefore <= time)
    .toSorted((a, b) => b.value - a.value)
    .slice(0, Math.max(0, Math.min(3, 50 - used)));
  if (meter === undefined) s.meters.push({ day: today, used: due.length });
  else meter.used = used + due.length;
  for (const claim of due) {
    claim.dirty = false;
    claim.open = true;
    claim.review += 1;
    claim.notBefore = time + 3600;
  }
});

export default pattern((s: PatternState<State>) => {
  const done = settle(s);
  const reviews = s.claims.filter((c) => c.open === true).map((c) => {
    const run = agent<{ verdict: string }>({
      prompt: ["Check this claim against its evidence.", c.text],
      inputs: { claim: c },
      key: c.review,
    });
    const saved = once(
      done,
      run.result === undefined
        ? undefined
        : { claim: c, review: c.review, verdict: run.result.verdict },
      c.review,
    );
    const failed = once(
      done,
      run.error === undefined
        ? undefined
        : { claim: c, review: c.review, verdict: "unreviewed" },
      c.review,
    );
    return { text: c.text, pending: run.pending, saved: saved.pending, failed: failed.pending };
  });
  return { file: file(s), touch: touch(s), pick: pick(s), settle: done, reviews };
});
```

- **Coalescing** works: any number of changes set one flag.
- **Cutoff** works in `settle`: write only when the verdict differs. A write of
  an equal value: whether the engine drops it was not checked.
- **Nothing sends `pick`.** There is no timer. An outside process has to.
- **The budget counts reviews, not money,** and it is a row that any verb of the
  pattern can write.
- `due` reads the whole collection, because it compares `notBefore` with a time.

### Cycles

The compiler accepts a rule whose handler changes the rule's own key. VIEW-64
says such a handler is refused for latest-state rules; that is not enforced. The
server stops at 32 passes. **It then writes the marker for the 33rd key as
refused** (`issues.rs:550`, `:609`), so that key never fires again. A loop of
the form "process 50, raise `generation`, repeat" therefore stops for good after
32 passes, unless its key also contains something that later input changes.

Markers are permanent for a key (EFFECT-61). A refused event is not sent again.
Put an attempt counter in the key where a retry must be possible, as
`cfs:src/patterns/cf-dinner-planner/main.tsx:215-231` does.

## 5. What would make the proposed forms hard or wrong

**All of them.** Handlers are synchronous, so `await generateObject(...)` in a
handler has no meaning. Callbacks may not capture state, only constants and
their own row, so pass verbs and not closures. Limits such as `maxRows` should
be literals, because they go in the plan. `cf test` fires no writer rules, so
each form also needs work in the test runner.

| Form | Fits | Hard or wrong |
|---|---|---|
| `onChanged(collection, handler, {by, maxRows, settle})` | Top level, beside `onInsert`. `by` can be a row callback, as `fields` is in `searchText` | See the list below |
| `work(view, {key, priority, settle, budget, run, save})` | `key` as for `once`; `priority` as a row callback; `save` as a verb | A view has no stored form, so "what became owed" needs the whole query each time until `Kept` or a cursor exists. `run` has to be a request value. `save` works after `agent` and is refused after `generateObject` |
| `wakeAt(time, handler)` | In a derived position with a stored time: `wakeAt(row.notBefore, verb, event)`. This is data and needs no clock in the body | A call in a handler would be a hidden write. The plan's `Schedule` trigger holds one text, not a time for each row. A changed time must replace the old one, so the key is the row and not the time |
| `every(period, handler)` | Top level, literal period; `RuleTrigger::Schedule` is in the plan format | No writer causes it, so it needs another principal. `InstalledBy` exists. Missed periods should give one event, not many |

For `onChanged`:

- **Whose authority?** `once` runs as the writer whose commit caused it
  (VIEW-90). A batch gathered over 20 seconds can have several writers. Batch
  for each writer, or name a principal. The plan has `Declared`; the source has
  no way to say it.
- **Whose label?** A firing carries the labels of everything that triggered it
  (VIEW-68). One confidential row in a batch would raise the label of all its
  results. Batch for each label class, as budgets already are (VIEW-69).
- **Removed rows.** A reference to a removed row is refused with `not-found`.
  The handler has to receive the key and the kind of change.
- **Its own writes.** Either skip changes made by the same rule, or an update to
  a watched row triggers itself.
- **Rows of another instance.** The importers' rows are in other instances.
  Lists through an `InstanceRef` need the unmerged branch of section 1. It
  covers reading; I did not check whether a rule can be triggered by such rows.
- **`maxRows`** cannot pass 4,096. Fuel for each event suggests 50 to 200.

`budget` should not be ordinary state. `once` has a constant 64 firings per
second for each rule and label class. A daily amount in money needs a counter
the engine keeps, which patterns cannot write, and a rule for what happens when
it is spent. Module 07 leaves "held or dropped" open.

## 6. Cheat sheet

Signatures are from `base/pattern-language/src/authoring.ts` and `search.ts`.

| Area | Form | Example | Limits |
|---|---|---|---|
| Pattern | `pattern((s: PatternState<State>, { viewer, utcDay }) => ({ ... }))` | `patterns/examples/counter/main.tsx` | Body is `const`, `if`, `return` (LANG-116). No `computed` or `lift`: derived values are expressions |
| Collection | `rows: Default<Row[], []>`; `push`, `remove`, `insertBefore/After`, `moveBefore/After` | `patterns/system/loom/main.tsx:131-170` | No `Map` or `Set` as state. A row type should name one collection. No `null` |
| `Writable<T>` | `get()`, `set(value)` | | Not needed in a handler: assign to `s.field` |
| Handler, verb | `handler<Event, State>((event, s, { issuer, sessionKey, time, utcDay, random }) => ...)`; bind with `add(s)`; return it to export it | `patterns/apps/topics/main.ts:122-143` | Synchronous. `time` is in seconds. `throw` refuses the event |
| Scopes | `PerSpace` (default), `PerUser`, `PerSession`, `Presence` | `patterns/apps/topics/main.ts:145-155` | Requests and `once` may not read `PerSession` or `Presence`. A user field needs `once<PerUser<T>>`, which fires only on that user's commit or read |
| Issue once | `once(verb, event \| undefined, key?)` gives `{ pending, result, error }` | `cfs:src/patterns/cf-dinner-planner/main.tsx:215` | Section 1. No labs pattern uses it |
| Agent | `agent<T>({ prompt, inputs?, tools?, profile?, progress?, key?, ceiling? })` | same file, line 219 | Section 1 |
| Generation | `generateText`, `generateObject<T>({ prompt, system?, context?, model?, maxTokens?, freshness_interval_ms? })` | `patterns/system/notes/translate.ts`, `patterns/apps/smart-rubric/extraction.ts` | Section 1 |
| Fetch | `fetchText({ url })`, `fetchJson<T>({ url })`; `fetch({ url, method: "POST", body })` in a handler | `patterns/examples/fetch-json/fetch-mock.ts:23` | The handler form returns nothing |
| Dialog | `llmDialog({ system, tools: { verb }, budget? })` gives `{ messages, pending, addMessage, stop, clear }` | `patterns/system/suggestion/question.ts:40` | |
| Search | `searchText(rows, query, { fields, weights?, match?, prefix? })`, `nearest(rows, key, target, { metric? })`, `embed({ sink, text })` | `patterns/apps/topics/main.ts:379-398` | At most 1,000 hits |
| Instance reference | `InstanceRef<Interface>`, `Members<Interface>`; `const p: InstanceRef<Shown> = Note({ title })` | `patterns/system/loom/main.tsx:139-147` | The target must export `[UI]`. There is no `asInstance` in the source tree |
| Pattern as a value | `PatternRef<In, Out>`, `kind.bind(inputs)` | `patterns/system/fabrichat/adapter.tsx:17` | No shipped use of `bind` |
| Found instance | `Wish<InstanceRef<T>, "home" \| "space", "name">` | `patterns/system/loom/main.tsx:76` | Check `isReady` or `undefined` first |
| Members | `members()`, `myRole()`, `onInsert(members(), verb)` | `patterns/system/loom/main.tsx:86` | `onInsert(s.items, ...)` is refused |
| Policies | `Confidential<T, clauses>`, `RequiresIntegrity`, `WriteAuthorizedBy<T, typeof handler>`, `RequiresOwner<Event>`, `AdmitsSender<Event>` | `patterns/apps/topics/main.ts:23-29`, `patterns/system/cfc/admin/project.ts:30` | |
| Time | `utcDay` in a view; `time` and `utcDay` in a handler | `patterns/apps/habit-tracker/main.tsx:69` | `once(v, e, utcDay)` compiles, and fires only when some event commits that day |
| Specified, not built | `Kept`, rules with schedule, mode or budget, `null` in stored types, incremental aggregates, held firings | | |

A module is limited to 64 KiB (`compiler/src/limits.rs:10`).

## 7. Building and running a pattern at run time

The path is `cf save`: the server compiles in a child process with no files or
network, verifies the plan, and installs it as an event of the space
(`server/src/compile.rs`, `server/src/source.rs:181-245`). `cf check` stops
before the install. Defaults: 2 compile workers, 30 compiles a minute for each
principal, 10 seconds, 256 MiB (`compile.rs:52-71`). **30 a minute is low if
each tool call is a compile.**

| Measured, release build, median of 7, machine heavily loaded | Wall |
|---|---|
| Compile a 30-line pattern, process start included | 14 ms |
| Compile (a) | 17 ms |
| Compile `patterns/apps/topics/main.ts` | 33 ms |
| `cf test`: compile, verify, install in process, run (a)'s 11 steps | 62 ms |

Install time on a server was not checked. There is **no run without an install**
on a server. The nearest is a branch (LIFE-21 to 23), where events send no
effects, but only an owner can make one. Report [03](03-harness-tools-cfc.md)
covers what a run entry needs.

A restricted dialect needs no new syntax: leave out `[UI]`, stored state, and
rules. The language already forbids loops, clocks and ambient access. What a
model would need is better diagnostics. In this study three different mistakes
produced `1:1 [PLAN-7] invalid executable` with no source position: a verb that
is not exported, a stored row in a prompt, and a state field read in a loop.

## 8. Tests

`cf test FILE` compiles and runs in process, with no server.

| Need | Control |
|---|---|
| Clock | Fixed. Only `wait(ms)` or `wait({ hours: 1 })` moves it |
| Model or fetch reply | `mock("model", { ok: "..." })` or `{ error: "..." }`, one reply each, in order |
| Several people | `t.owner`, `t.writer`, `t.reader`, `t.sender`, `t.stranger`, `.session(name)` |
| Refusals | `.refused("budget")` and nine other classes |
| Events of `once` | **Not sent.** The value stays `pending: true` after `wait`. Export the verb and send the event from the test, as I did |
| `agent` replies | **None.** `mock("harness", ...)` had no effect |
| Rule budgets, hop limit, deferral | Not reachable |
| Order of events | Seeded: `--seed N` |

A pipeline built on `once` or `agent` therefore has no end-to-end pattern test.

## 9. Gaps

| Need | Closest construct | Missing | Smallest change |
|---|---|---|---|
| Learn that a rule stopped | VIEW-69, VIEW-94 | A failed query is skipped | Record the failure where the installer sees it, with the limit's name |
| Rule cost follows the change | VIEW-35, VIEW-63 | Key ranges for triggers | Skip the scan if the event wrote no relation the query reads. Then load only those relations |
| Process rows since a cursor | the store's change index | A source form | `onChanged`, for each writer and label class, with a literal `maxRows` |
| Wake at a time | VIEW-71, `RuleTrigger::Schedule` | Source form, one time for each row, firing after a wake | `wakeAt` in a derived position |
| Quiet period | EFFECT-26 | The server passes 0 | A literal `settle` on `once`, through the existing deferred scan |
| Unattended small-model call | EFFECT-37, LANG-137 | Everything but `agent` needs a reader | Let `generateObject` be issued as `agent` is, allowed in `.map` |
| Rows in a generation's prompt | EFFECT-28 | Compiler refuses | Lower the request as the issue query is lowered |
| Record a generated answer | LANG-136 | Refused as a scope error | Treat the response relation as space scope |
| Daily budget and priority | VIEW-69 | Constant 64 per second | A counter kept by the engine and an order on held firings |
| Exact counts and groups | VIEW-19 to 30, LANG-83 | Compiler never emits them | Make `Kept` real for filter, map and count. Until then, refuse it |
| Large joins | VIEW-55 | No join operator emitted | Lower equality on a column to a lookup, in views as in handlers |
| Predictable lookups | LANG-126 | Depends on how the key is spelled | Accept event fields, row fields and references as keys. Until then, print a notice |
| Lists of another instance's rows | `InstanceRef`, DATA-52 | Not in HEAD | Merge the `codex/4786-integration` work, then allow such a list in a trigger |
| Components | module 07, recursive walk | No recursion | None needed for merging. Splits need a chain of events, so raise or renew the hop count for declared loops |
| Tests of pipelines | LIFE-83 | The runner has no writer rules | Fire them in `cf test`, and accept `mock("harness", ...)` |

## Not checked

`once` and `agent` inside `.flatMap`; `searchText` over a computed list; an
anti-join of two stored collections; joins with many left rows; any behavior on
a running server, including the silent skip and the 33rd pass, which I read in
the code and did not reproduce; install time; modules 05 and 16 beyond a skim;
any result on a build of HEAD.
