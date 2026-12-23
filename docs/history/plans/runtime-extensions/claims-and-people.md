---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for a claims pipeline and the people reconciler as of 2026-12-22."
---

# The people reconciler becomes rows, a grouping step, and a work queue

The rules that decide who is the same person are about 5% of the code, and the
data is small. The platform lacks views that stay current over tens of thousands
of claims, an operator for connected groups, and a way to limit model work per
day. Until the first exists, a handler can do the work when a claim arrives.

## What the running system shows

| Finding | Number | Consequence |
| --- | --- | --- |
| Size | About 27,000 claims, 11,000 source records and 9,600 persons. 93% of persons are a single record. | One space can hold it |
| Largest group | About 120 records, or 18 when identifiers with more than 20 holders are ignored | No giant component, so recomputing one group is cheap |
| Wasted refreshes | About two thirds had no identity-relevant change. All refreshes together, with and without such a change, took about two hours a day. | Counters and "last seen" must not be inputs to identity |
| Real changes | A few dozen records a day | Work per changed group is tiny. Computing everything again after each change is what must be avoided. |
| Code | 203,091 lines, of which 10,662 are matching rules | Most of it is storage, recomputation, serving and review |
| Claims in the intention engine | 88% have the kind `notes`. None records what it rests on. | Contradictions can only be found once writers supply a predicate and a value |

These are aggregate counts from one production instance, rounded. Component
sizes ignore today's trust gates, so they are upper estimates.

## A common claim format

```ts
interface Subject { kind: "record" | "identifier" | "page"; key: string }
interface Predicate { name: string; single: boolean }

interface Claim {
  subject: Subject;
  predicate: Predicate;
  value: string;
  object?: Subject;          // for a relation between two subjects
  says: "is" | "is not";
  from?: string;             // when it holds in the world
  to?: string;
}
interface Support { claim: Claim; source: string; revision: string; passage: string }
interface RestsOn { claim: Claim; base: Claim; group: number }  // any one intact group is enough
interface LookedFor { claim: Claim; query: string; at: number }  // what was searched, found or not
interface Withdrawal { claim: Claim; replacedBy?: Claim }
interface Seen { claim: Claim; last: number; count: number }   // no rule reads this
```

Trust and visibility are not fields. They are the row's integrity and label, so
a writer cannot claim them for itself. The confidence number goes away, because
nobody calibrated it.

`LookedFor` matters because a claim can become wrong when a new record arrives,
even though everything it cited is unchanged. In a [2026
evaluation](https://arxiv.org/abs/2611.02338), dependencies recorded only as
citations missed 17 to 32% of the claims that had changed.

## Finding contradictions is a view, once views are incremental

```ts
// Illustrative, not compiled.
const clashes = standing.flatMap((a) =>
  standing.filter((b) =>
    b.subject.kind === a.subject.kind && b.subject.key === a.subject.key &&
    b.predicate.name === a.predicate.name && before(a, b) &&
    (sameAnswer(a, b)                    // compares value and object
      ? a.says !== b.says                // "is" against "is not"
      : a.predicate.single && a.says === "is" && b.says === "is")
  ).map((b) => ({ a, b, evidence: digest(a, b) }))      // NEW: digest()
);
```

Written like this over about 27,000 claims, the view would be refused today,
because [joins are computed in
full](broad-reactivity.md#how-far-the-runtime-gets-today) and stop at a few
thousand rows. Until that changes, the handler that adds a claim looks up the
other claims about the same subject and stores what conflicts.

A contradiction between a private claim and a public one is visible only to
someone who may read both. A view gives this without help from the author. A
handler needs the right to read both, and stores the result under their combined
label.

## Grouping records into persons: three options

### Option A: a native `connected` operator

```ts
// NEW operator. One output row per member, so nothing is renamed when groups change.
const people = connected(links, {
  from: (l) => l.a,
  to: (l) => l.b,
  apart,                 // rows that say two members are different
  first: bestReference,  // picks the member that represents the group
  limit: 64,
});
// { member, representative, size, state: "one" | "contested" | "over-limit" }
```

Advantages:

- The result depends only on the rows and never on arrival order
- Cost follows the touched group
- Also serves mail threads, duplicate records and households

Limits:

- New trusted code in the engine, with a proof obligation for its labels
- Removing a link walks the whole old group

### Option B: a handler that maintains a group column

Advantages:

- Works today with no platform change. A tested handler merged two groups of
  2,025 claims in one event.
- `src/lib/people_index/` on CFS main already does this in 1,870 lines

Limits:

- Derived data written by a handler, which the language otherwise forbids
  (LANG-51)
- Each pattern repeats the algorithm
- Splitting a group is the hard part. Without loops or recursion it takes a
  chain of events, and the server stops a chain after 32.

### Option C: general recursive queries

Advantages:

- Covers reachability, hierarchies and permissions too

Limits:

- Maintaining recursion under deletion is hard, and every author can write an
  expensive one
- Cuts and size limits do not fit the general form

**A warning from published work.** Joining everything that is linked fails badly
when links are imprecise. In one [2026 study](https://arxiv.org/abs/2607.26298)
the F1 score fell from .667 to .002, because sparse records acted as bridges
between people. The rules in CFS are safer, since they link on shared addresses
and not on similarity scores. Even so, the operator needs the size limit, the
"different" statements, and a rule that a name match alone only proposes a join.

**Recommendation: B as the prototype, then A.**

The handler version tests the rules on a copy of a real store. It later serves
as a second implementation to check the operator against.

## The pipeline

| Step | Form | Runs | Stops when |
| --- | --- | --- | --- |
| Take in and normalize | Handler | Per batch from a source | The content is unchanged |
| Group, derive, find contradictions | Views when incremental, a handler until then | In the same commit | Always, one pass |
| Withdraw with everything that rests on it | View over `RestsOn` | In the same commit | One level, because bases are flattened |
| Re-check when a source changes | Test whether the cited passage is still there, then a small model call | Test always, model within a budget | The passage is still there. In CFS, about 90% of re-checks led to no revision. |
| Expand a claim, settle a contradiction | Agent run | By priority, within a daily budget | Nothing found is stored as a result |
| Ask the person | View over open contradictions | One open question at a time | Answered, or the evidence changed |

Three rules keep it from running forever. A derived claim is never evidence for
the same operation. Each piece of model work is keyed by a digest of everything
it examined, including searches that found nothing. A result is written against
the evidence it read, and if that changed meanwhile it is kept as history only.

The budget and the priority order are the shared piece described under [Broad
reactivity](broad-reactivity.md).

## Two questions that come first

### What does a reference to a person name?

CFS has two active designs that disagree. `people-rearchitecture` gives each
person a key that is forwarded after a merge. The backbone proposal (pull
request 13440, whose first stages are on main) has no key: a stored row names a
source record, an identifier or a page, and the group is looked up.

The second fits the new runtime better. A merge or split then rewrites nothing,
whereas about a tenth of the person files today are forwarded or retired ids.

### Who may see that two records are one person?

Labels work well for claims and badly for groups. If a private statement says
two people are different, a viewer who may not read it computes a wrong join,
and telling them reveals the statement.

The proposal is to group once with the owner's full view, and release to others
only which of the records they can already see belong together. That needs a CFC
ruling. Until then the grouping can be visible to the owner only.

## Risks

- **A changed identity decision reaches someone.** A wrong join is harmless on a
  page and harmful in a sent message. The new grouping should drive display
  first, while sending keeps requiring a confirmed address.
- **Consumers.** 145 modules and about 300 entry points read the current store,
  so two systems will answer for a while. Moving one question at a time limits
  this.
- **Privacy rules.** About 19,500 lines decide who may see whom. They cannot be
  deleted until the labels that replace them are enforced.

There is data to compare old and new: 194 rule cases, 80 of them ruled by the
owner, and 35 scenario stores. A person's own identity statements should only be
used on that person's machine.
