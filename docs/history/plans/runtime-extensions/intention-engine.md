---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for moving the CFS intention engine as of 2026-12-22."
---

# The intention engine can shrink to a few patterns, but its judgment has to stay

Rows, views and labels can replace most of the storage, journal and permission
code. They cannot decide whether a message matters, which want a fact serves, or
whether a sentence is supported by its source. The hardest part of the move is
keeping the ability to test a change against recorded weeks.

## Where the money goes

| Work in one week | Share of estimated cost | What would change it |
| --- | --- | --- |
| Re-checking cards the engine already has | 66% | Depend on the passages a run read. Index standing questions and match new messages against them. |
| Briefs for new messages | 13% | Read-only programs in place of about six turns |
| An evaluation replay that ran that week | 8% |  |
| Pattern ideas, judging and building | 6% | Finding and reusing a published pattern |
| Choosing what to show | 4% |  |
| Needs, time windows, start of day | 3% | Scheduled wakes |
| First reading of every message | 0.5% |  |

The shares are estimates at list prices for one week in December on one
production instance. "Wrote no card" does not prove waste: some of those runs
may have written a claim, which was not counted. Typed requests are almost
absent from this data, so the figures describe the engine's reaction to arriving
messages.

## What replaces the surrounding code

| Part | Lines | Outcome | Replaced by |
| --- | --- | --- | --- |
| JSON and SQLite stores, recovery | 7,400 | Goes | Rows, one transaction per event, views |
| Read receipts and evidence | 5,000 | Mostly goes | Labels and the run's journal, once the journal records how much of a source was read |
| Authority and outgoing acts | 6,000 | Checking goes | Trusted gestures and grants. Reading what the person's words permit stays. |
| Release into a social space | 700 | Comparison goes | The flow check at the space boundary |
| Trigger scheduling and served sets | 7,900 | Shrinks | [Changed-row rules and the work queue](broad-reactivity.md) |
| Waiting for a time or a reply | 3,900 | Shrinks | Rows, a rule and a scheduled wake |
| Budgets and prices | 1,000 | Moves | One budget with priorities in the platform |
| Checking a brief's answer | 3,100 | Splits | See the next table |
| Finding an existing matter, trust, preferences | 3,100 | Stays | Search helps, but the decision is a judgment |
| Evaluation and replay | 6,900 | Stays | Needs help from the platform |

The whole engine is about 122,000 lines. This table covers only the mechanisms
the study examined.

## Where CFC stops

| A label or grant can decide | Only the engine can decide |
| --- | --- |
| Was this source read in this run? | Does the passage support the sentence? |
| May this act go out under this want or tap? | Did the person's words ask for this act? |
| May this text be shown in this space? | Did the person want this fact shared? |
| Is this address in the person's records? | Is it the right person? |
| Has the source changed since the run began? | Does the change matter? |

The open draft of CFC section 13.14 (specs pull request 84) already works
through this engine in detail and should be the starting point.

## A thin version

```ts
// Illustrative, not compiled. Five instances: wants, situation, matters, attention, work.
// Rules live in "work", never beside a message store: each event reads the whole instance.
interface Want { words: string; reading: Reading; live: boolean }
interface Bearing { message: Message; want: Want; line: string }

// 1. Read arrivals in batches. The handler tests in code and stores candidates.
//    One agent request per batch then does the first reading.
onChanged(messages, triage, { by: (m) => m.thread, maxRows: 50, settle: "20s" });   // NEW

// 2. Matters with something no run has seen. About 1,500 matters, one stored mark each.
const owed = matters.flatMap((m) => {
  const state = digest(m.bearings, m.doubtfulClaims);                              // NEW
  return m.servedState === state ? [] : [{ matter: m, state }];
});

// 3. One agent run per matter and state, most urgent first, within the budget.
work(owed, {                                                                       // NEW
  key: (o) => [o.matter, o.state],
  priority: (o) => (o.matter.bearings.some(isArrival) ? 2 : 1),
  settle: "2m",
  budget: "preparation",
  run: (o) => agent<BriefResult>({ profile: "brief", inputs: { matter: o.matter } }),
  save: markServed,
});

// 4. A want that waits for a time.
wakeAt(wait.due, resumeWant);                                                      // NEW
```

During a run the agent changes matters and cards through their verbs. Today a
brief writes nothing until its final answer, which is then checked in one piece.

## One label per run is too coarse

A brief reads mail, calendar, people and the web, then writes several cards. If
each card carries everything the run read, a work card cannot be shown at work
because the run also read a family message.

### Option A: accept the run's label

Advantages:

- Simple and safe
- Enough while all cards are shown only to their owner

Limits:

- Blocks sharing cards
- Needs the run's label on the harness's writes to the fabric (AGENT-29)

### Option B: separate reading and writing runs

One run per source returns a small typed result. A writing run combines only the
results a card needs.

Advantages:

- Uses only existing CFC rules

Limits:

- More runs and tokens
- A reader that does not see the whole situation judges worse

### Option C: programs that hold values

The model combines sources in [programs](code-as-tool-calls.md) and sees only
what it needs. Each output keeps its own label.

Advantages:

- The narrowest labels, at no extra model cost

Limits:

- Does not help where the model must read the text to judge it

### Option D: a trusted check of citations

A small separate judge sees only a sentence and the passages it cites. If they
support it, the sentence takes their label alone.

Advantages:

- Fits how the engine already works

Limits:

- Which true sentence the model chose to write can still reflect private text it
  read. Allowing this is a new CFC rule.

**Recommendation: A first, C where values only pass through, B where text must
be judged.**

Try D on recorded briefs before asking for a rule. Cards that stay with their
owner need nothing beyond A.

## One run per matter, or one per moment?

A run per matter is cheaper and easier to key. It misses that two matters fall
on the same evening. Card-to-card checks exist for that reason, and they have
the best yield of all re-checks, at 46%.

The proposal is one run per matter, and one cheap ranking call over all cards
when the set changes. That ranking call exists today.

## Order of the move

| Step | What moves | Needs |
| --- | --- | --- |
| 1 | Records and claims into one instance. The existing commands become its verbs, and the Python engine calls them. | Load test only |
| 2 | Wants, waits and cards. "What is eligible" becomes a view that the Python loop reads. | Load test only |
| 3 | Briefs call verbs during the run in place of one final answer | Run labels on harness writes |
| 4 | The Python loop is replaced one kind of trigger at a time, starting with re-checks | Changed-row rules, work queue, scheduled wake |

The first two steps need no new engine feature, and the claims pipeline needs
step 1 as well. In step 2 the view must take the arriving message as a
parameter. A view that tests every want against every message was refused at 15
messages with 200 wants.

## Keep the ability to replay

The engine is tuned by replaying recorded weeks with a changed prompt or rule.
Those tools are tied to the Python stores. On the runtime a replay needs a copy
of a space at a past point, a clock the caller sets, recorded answers for model
requests, and a comparison of two runs. If this is not ready before step 4,
later changes to the engine cannot be checked.

## Pattern generation

A build is a sandboxed coding job of about 33 minutes and 4.7 million tokens,
mostly cached. Plan verification can replace most of the checks at publication,
and a preview becomes a temporary instance. The build itself changes little.
Reusing a published pattern saves more than a faster build, and that depends on
search across patterns.
