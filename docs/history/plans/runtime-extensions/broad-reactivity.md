---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for broad reactivity as of 2026-12-22, before the first steps were built."
---

# Notice changes at once, and run expensive work later by priority

The intention engine and the claims pipeline need the same addition, and
importers need part of it. A view can state what needs doing. Two things are
missing: keeping such a view current without computing all of it again, and
running the work in batches, after things settle, most important first, within a
budget.

## What over-triggering costs today

| Where | Measured or read | Cause |
| --- | --- | --- |
| Intention engine | About 80% of the completed brief runs of one week re-checked cards the engine already had. 65% of those wrote no card. Re-checks were about 66% of the estimated cost, and briefs for new messages 13%. | A card depends on everything its run could see, and not on the passages it used |
| People reconciler | About two thirds of the refreshes had no change that matters for identity | Counters and "last seen" are inputs |
| Importers | 62% of Gmail polls, 98% of Drive polls and 99% of Linear polls found nothing | Fixed intervals |
| Runtime rules (`once`, `agent`) | Every applied event loads all collections of the instance and evaluates each rule's whole query. Firings are capped at 64 a second and each one is its own commit, so 10,000 imported rows need at least 156 seconds. | A rule has no memory of which rows it has handled |

The intention engine's figures are counts from one production instance over one
week in December. The cost shares are an estimate at list prices. The runtime
figures come from reading the code.

The engine already contains hand-written controls for this: sets of what was
already served, cheap checks before expensive ones, minimum intervals and a
daily limit. Most have a comment recording the failure that led to them. They
are a tested list of requirements for the general form.

## How far the runtime gets today

The compiler marks every view to be computed again in full. It never produces a
join operator, and `Kept<T>`, which should make a view incremental, is accepted
and changes nothing. The incremental forms are specified (VIEW-19 to 30,
LANG-83) but cannot be reached from source. The engine already contains parts of
them: incremental transformations and indexed joins that only a test calls, and
stored counts and sums that no compiled pattern declares.

| Query over short rows | Runs at | Refused at |
| --- | --- | --- |
| One output per row, the shape a `once` rule needs | 12,600 rows | 14,400 rows |
| A filter on whether a stored field equals a value, with no matching row | 40,000 | 60,000 |
| One row joined to many | 4,000 | 6,000 |
| 200 wants, each tested against every message, as a view | 12 messages | 15 messages |
| 8,000 wants looked up by key in a handler | 100 messages | not reached |

These limits come from `cf test` with binaries built near main, not from a
running server. The author sees only `query refused: Limit`. On the server, by
reading the code, a rule whose query is refused does not fire and nothing
records it.

So the runtime is good at work done inside the event that brings the data, and
weak at work that should follow later.

## What can be written today

The state is kept on the rows. Each change sets a mark, and one handler applies
the interval, the order and the daily budget. This handler passed its test:

```ts
/** Sent on a schedule from outside. */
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
    claim.open = true;                 // a rule starts one agent per open claim
    claim.review += 1;
    claim.notBefore = time + 3600;
  }
});
```

Four things are wrong with it. Nothing in the runtime can send `pick` on a
schedule. The budget is a row that any verb of the pattern can change. Every
change must go through a verb that sets the mark, so it cannot cover rows of
another pattern. And the rule that starts the agents still reads the whole
instance after each event, so it must not live beside a message store.

## The proposed split

```mermaid
flowchart LR
  A["Commit, or a clock wake"] --> B["Views: list what is owed"]
  B -- items --> C["Work queue: settle, priority, budget"]
  C -- admits --> D["Run: code or model"]
  D -- "a stored result, which removes the item from the list" --> B
```

A commit or a clock wake updates views. The views list what is owed. A queue
holds owed work until it has settled, orders it by priority and admits it within
a budget. A run stores a result row, and that row removes the item from what is
owed.

Views never call a model. "Owed" is computed from the current rows, so a missed
event, a restart or a crash loses nothing. The work queue is new. The views need
the incremental forms to work above a few thousand rows.

## Option A: add limits to the rules that exist

```ts
// NEW: the third argument.
once(refresh, change && { change }, { settle: "5m", latest: true });
agent<Brief>(request, { settle: "2m", perDay: 40 });
```

Advantages:

- Smallest change. Latest-state mode (VIEW-64) and the request interval
  (EFFECT-26) are already specified.
- Useful for every pattern that calls a model

Limits:

- The whole query still runs for every event
- One firing per row, so no batches
- Limits belong to one rule, so rules cannot share a budget or be ranked against
  each other

## Option B: a rule over the rows that changed since it last ran

```ts
// NEW: the handler receives a batch, and the position is saved with its writes.
onChanged(messages, readArrivals, {
  by: (m) => m.thread,   // rows of one thread arrive together
  maxRows: 50,
  settle: "20s",
  ownWrites: false,      // changes made by this handler do not wake it
});

const readArrivals = handler<{ rows: Message[] }, State>(({ rows }, state) => {
  for (const row of rows) {
    if (mayMatter(row, state.wants)) state.bearings.push({ message: row, asked: true });
  }
});
```

Advantages:

- Cost follows the size of the change
- One commit per batch. A bulk import gets a slower lane of its own and does not
  delay new messages.
- The store already keeps a change index. Saved positions exist between spaces,
  and a position for each rule would be new.

Limits:

- New syntax and a new rule kind in the engine
- It reports that a row changed and not whether the change matters. The handler
  decides that.
- A handler with a new version starts from its old position, so past rows need a
  deliberate re-run
- A batch may mix writers and labels. One private row would raise the label of
  all results, so the platform has to batch per writer and label.
- A removed row can only be reported by its key

## Option C: a queue over a view of what is owed

```ts
// An ordinary view: matters whose current state no brief has seen.
const owed = matters.flatMap((m) => {
  // NEW: digest(). BRIEF_VERSION names the prompt and the model.
  const state = digest(BRIEF_VERSION, m.bearings, m.openClaims);
  return briefs.some((b) => b.matter === m && b.state === state)
    ? []
    : [{ matter: m, state, arrival: m.bearings.some((b) => b.asked) }];
});

// NEW: the platform picks from the view.
work(owed, {
  key: (o) => [o.matter, o.state],
  priority: (o) => (o.arrival ? 2 : 1),
  settle: "2m",
  budget: "preparation",          // shared by every queue that names it
  run: (o) => agent<Brief>({ profile: "brief", inputs: { matter: o.matter } }),
  save: saveBrief,
});
```

Advantages:

- Nothing is lost when an event is missed, because the list is computed from the
  rows
- The list is visible. A page can show what is waiting, why, and what it would
  cost before it runs.
- A new prompt or model makes everything owed at once, and the queue spreads
  that out at low priority

Limits:

- The largest addition of the three
- The author must choose what goes into the digest. Too much brings
  over-triggering back, and too little misses changes.
- This view is a join, and today it would be refused at a few thousand rows. It
  needs incremental views, or marks on the rows as in the handler above.

## Option D: bring in an incremental dataflow engine

Systems such as Materialize and Feldera keep complex queries current at high
speed. They hold joined state in memory about as large as their inputs, and
rebuild it after a restart. Tens of thousands of mostly idle spaces would each
pay for that. The runtime's own approach, recomputing the groups a change can
reach, suits this data better.

**Recommendation: a scheduled wake, then B, then C over marked rows. Build
incremental views in parallel.**

B reads the store's change index and needs no incremental view. C works on
marked rows first, and on any view once views are kept current for filter, map,
count and equality joins. D is not worth pursuing.

## A small model call cannot be a step yet

The cheap reading of every message needs `generateObject` to run for each item,
without anyone looking, and to pass its answer on. The specification already
allows this. The compiler refuses it.

| What is needed | Specification | Compiler today |
| --- | --- | --- |
| One request per item, inside `.map` | Allowed, as one rule over the collection (EFFECT-28) | Refused. A request is only accepted at the top level of the pattern. |
| Text from a collection in the prompt | Allowed. A request is an ordinary expression over the pattern's values (LANG-65). | Refused. The request may use single stored values, but no field of a row in a collection. |
| The answer starts a handler through `once` | Allowed. A rule counts as a reader, so nobody has to look (EFFECT-19). | Refused, with a message about session fields that does not name the cause |

```ts
generateObject<Topic>({ prompt: s.question });                               // accepted: one stored value
generateObject<Topic>({ prompt: s.messages.map((m) => m.text).join("\n") });  // refused: a field of stored rows
```

The present way around the second case is to have a handler copy the text into a
stored string first, as `patterns/apps/smart-rubric` does. So this needs the
compiler to catch up with the specification, and no new design.

### Until then, `agent` can do it in batches

`agent` has none of these limits, and the harness itself is cheap. On the
reference server a run reached the model in 8.4 ms, a durable step took 3.6 ms,
and a run in progress held 623 KiB. The first reading of a message takes the
model about 7 seconds. What limits `agent` is the number of calls, not their
cost:

- A worker runs eight requests at a time for each person. At 7 seconds each that
  is about one a second, so 10,000 single messages would take over two hours.
- Each request adds at least two events to the space, one to claim it and one to
  store the answer.
- A worker has to be connected. CFS runs one, and the plain server does not.

With 20 to 50 messages in one request, as the intention engine does today, none
of this matters at a volume of several hundred signals a day.

## Pipelines cannot be tested

`cf test` does not fire `once` or `agent`, so a test has to send those events by
hand. Any of these options needs the test runner to fire rules and to accept
recorded agent answers.

## A scheduled wake is needed by all of them

```ts
wakeAt(wait.due, resume);      // NEW: one row, one time
every("1h", refreshTokens);    // NEW: a period
```

Most of this exists below the language. The plan format has a schedule trigger,
the server has an indexed table of due times, and a thread wakes the spaces.
Three parts are missing: the syntax, the code that writes a due time, and
running the rule after the wake. Today the due time is also cleared before any
event commits, so a crash in between would lose the wake.

## Depend on what was read, not on what could be read

The largest saving in the intention engine would come from recording which
passages a run used. A result then becomes doubtful only when one of those
passages changes.

```ts
interface Read { run: Run; row: string; revision: string; passage?: string; query?: string }

// Cheap test in code first. Only a moved passage reaches a model.
const doubtful = reads.filter((r) => r.passage && !current(r.row).text.includes(r.passage));
```

A label cannot answer this. It says what may have influenced a result, which is
an upper bound. The older harness reports each read with its reference and
revision. The study found no such list in the Rust harness's records, so CFS
rebuilds it in Python.

## What needs a ruling

- **A shared budget can reveal hidden work.** If private work uses up the
  budget, a delay elsewhere shows that it ran. VIEW-69 avoids this with a
  separate budget per label class. One budget per person is safe only if
  everyone who can see the delay may also know about that person's private work.
- **Who the rule runs as.** `once` and `agent` run as the writer of the row. A
  row written by an importer would start an agent as the importer. The owner
  needs a way to authorize standing work in advance.

## Test before building

Replay a recorded week of arrivals against a simulation of B and C, and compare
model calls, delay and missed items with the current engine. The digest rules
are the risky part, and this tests them without any engine change.
