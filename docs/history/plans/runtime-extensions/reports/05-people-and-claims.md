---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "How the CFS people reconciler worked on 2026-12-22, seen as a claims pipeline."
---

# The people reconciler as a claims pipeline

Research report, 2026-12-22. cfs read at `row-runtime` 3171f5f593 and
`origin/main` 4c86e0777e; labs at `origin/main` of the same day. "Live" numbers
are mine: aggregate counts from one production instance, files opened read-only,
no contents recorded. Counts of claims, records and persons are rounded. "Doc"
numbers name their document. "Inference" marks my own reasoning.

## Conclusion

1. **The identity problem is small and the machinery around it is large.** Live:
   about 27,000 claims, 11,000 source records and 9,600 persons, of which about
   93% are one record. The five main directories hold 203,091 production lines;
   files that match by name to matching rules hold 10,662 of them (5%).
2. **The work done is out of proportion to what changed.** Live, 200 refreshes
   over 8.2 days: 128 had no identity-relevant change and still used a third of
   the time. The other 72 changed about 320 records in total. All 200 took
   61,965 s of wall time, collection included: about 2.1 hours a day, or 196 s
   per changed record.
3. **The replacement needs one new native operator: connected components with
   cuts and a size limit.** Everything else that decides identity is equality
   joins, small pure functions, and the owner's statements. The minimum cut in
   today's graph code can be dropped: it never ran on the store that was
   measured (doc: `recompute-cost-assessment.md`).
4. **The trigger problem is mostly a data-layout problem.** Keep "last seen" and
   counts in a separate relation that no rule reads. Key each piece of model
   work by a digest of the exact evidence it examined. `once(verb, event, key)`
   already gives "at most once per key".
5. **Background agent work cannot be bounded in the language today.** The
   compiler gives every `once` and `agent` call the same budget: 1,000,000 fuel
   and 64 effects per 1 second (`lower/issue.rs:328`). An author cannot say "20
   a day". The compiler also emits no schedule trigger, though the plan format
   has one.
6. **No stored row should refer to a person group.** It should refer to a member
   (a source record, an identifier, or a page). Then a merge or a split rewrites
   and forwards nothing. Live, 11% of the person files today are forwarded or
   retired ids.
7. **Two people designs are active and they disagree** on exactly this point:
   `people-rearchitecture/` (one opaque key per persona, forwarded after a join)
   and the "people backbone" proposal (commonfabric/loom PR 13440, open, waiting
   for the owner; no key at all). The first stages of the second are already
   merged on `main`. They also disagree on names: the first joins records with
   the same full name for display (M5, ruled 2026-12-09); in the second a
   display name connects nothing. The owner has to choose before the platform
   work starts.
8. **Labels help with claims and are hard for clusters.** A contradiction found
   by a rule gets the right label with no extra work. A person joined through a
   private claim needs a release rule that CFC does not have yet.

## 1. What the stack does

```text
about a dozen connections (live), about ten source systems with claims
  -> emitters: one claim per (record, field, value), with trust and tallies
  -> claims store (JSON shards)  + owner's decisions and edits (append-only)
  -> gates: trust, subject kind, relay and list addresses
  -> block: records that share an identifier value, or a name key
  -> match: shared-identifier policy -> SAME / SEPARATE / ask
  -> cluster: union-find, then minimum cut against "not the same" statements
  -> assign ids: the largest prior member set keeps the id; others forward
  -> resolve fields: owner > observed > derived, current / former
  -> facets, stars, groups, reach (who may be written to, at which address)
  -> review questions; model-based proposers (names, nicknames, subsets)
  -> publication: indexes, names database, serving store, change notices
  -> consumers: Weaver, agents, send/share/invite, wants engine, search
```

| Stage | Lines | Largest files |
| --- | --- | --- |
| Store, recompute, publication | 33,630 | `canonicalizer.py` 11,910; `store.py` 10,628 |
| Facets, groups, stars, reach | 19,471 | `facet_entries.py` 4,405; `entry_reach.py` 3,400 |
| Questions, importance | 18,618 | `answer_leverage.py` 3,510; `set_composition.py` 2,323 |
| Owner's statements, adding people | 17,883 | `people_add.py` 7,429; `decisions.py` 3,005 |
| Claims and field resolution | 17,821 | `field_layers.py` 5,611; `resolve.py` 4,569 |
| Serving copy (`people_serving`) | 16,972 | |
| **Matching rules** | **10,662** | `matching.py` 2,188; `kind_heuristics.py` 1,308 |
| Discovery, onboarding | 9,406 | |
| Experiments, audits, comparison | 7,733 | |
| Handles and ids | 5,692 | `handles.py` 4,282 |
| Model-based proposers | 5,563 | `durable.py` 1,566 |
| Stitches (other entity types) | 3,876 | |
| Not classified | 35,764 | |

Source: my `wc -l` over `src/lib/canonical/{people,core,stitches}`,
`people_serving` and `people_discovery`, sorted into stages by file name, so
stage totals are approximate. `people-rearchitecture/summary.md` counts about
21,000 lines of matching rules with a wider definition. All files with a
people-like name: 280,630 production and 488,694 test lines.

**Consumers** (doc: `people-rearchitecture/summary.md`): 145 modules import 742
names; about 300 commands, routes and reads; 33 caches or copies outside the
store; 7 implementations of "who is this email address".

**How results reach the fabric on `row-runtime`.** They mostly do not. I found
two paths:

- The harness tool `loom_people`, which a pattern can name for an `agent` run
  (`src/patterns/cf-dinner-planner/main.tsx:222`).
- `cf-people-picker`, whose verb `publishPeople` takes `{entityId, displayName,
  at}` rows (`picker.ts:33`). I found no production caller, only patterns and
  tests. It stores the canonical person id as a string, although
  `references-and-identity.md` rules that id reassignable.

So no people store in the fabric has to stay compatible.

## 2. The rules

`people-join-rules/rule-index.md` lists 75 rules. Of these, 60 are written in
more than one place, 13 copies differ, and 10 statements contradict each other
(doc: its README).

| Kind of logic | Examples | Form in the new runtime |
| --- | --- | --- |
| Normalization | email, phone, name words | Pure function; the phone rules may deserve a native library function |
| Gates | trust at least "observed"; the address is a relay or list | View: filter and join to a list relation |
| Deterministic join | two records hold one identifier | View: equality join |
| "This identifier is shared" | 3 or more different names, or more than 20 holders | View: a pure function over one identifier's bounded holders |
| Transitive sameness | a=b, b=c | **Native: connected components** |
| Veto | owner says "different" | Input to that operator (cuts). A lookup, not an algorithm |
| Minimum cut | which edge to drop when a veto is violated | Drop it. Mark the group contested and ask |
| Name join | same full name, with holds | View: equality on a name key, then a pure comparison |
| Nicknames, initials, subsets | "same person?" | A table and a pure function make a proposal; it never joins |
| Subject kind | person, business, list | Pure score over a record's claims; a model call for the remainder |
| Precedence between sources | owner, then observed, then derived | View: first row of a group in an order (VIEW-88) |
| Recency, current and former | newest wins; moved house | Same view, with the date in the order |
| Owner's statements | same, different, not theirs, withdraw | Handler that writes a statement. Absolute, never recomputed |
| Id inheritance after a split | largest set keeps the id | Not needed if nothing refers to a group (section 5) |
| Model judgments | same-name cases, relationships | `agent` or `generateObject`; the result is an unscreened claim |
| What to ask, in what order | one answer settles many cards | View over open contradictions; group by component |

No rule needs similarity search over the population: today's code already blocks
by shared values and name keys.

`origin/main` shows how small the core can be. `src/lib/people_index/` is 1,870
lines in 11 files. `connecting.py` (122 lines) holds the whole join rule.
`index.py` re-derives only the groups a snapshot touched, in one SQLite
transaction, and the result does not depend on arrival order. It omits name
joins, kind scoring and proposals.

## 3. Incrementality

### Now

The branch has three modes: skip when only observations changed, a scoped
recompute of the changed closure merged into a whole plan (`scoped_plan.py:1`),
and a full recompute. Publication still rebuilds whole-store files.

| Live, 14 to 22 December (200 runs, `review-refresh-timings.jsonl`) | Runs | Total wall | Median | 90th percentile |
| --- | --- | --- | --- | --- |
| No identity-relevant change | 128 | 20,301 s | 37 s | 500 s |
| 1 to 10 records changed | 65 | 31,020 s | 244 s | 1,201 s |
| More than 10 (at most 86) | 7 | 10,645 s | 1,674 s | 3,967 s |

- Collecting claims: median 42 s, maximum 1,155 s. Emitters used 4,486 s of CPU
  inside 26,273 s of wall time, so most of it is waiting on a loaded machine.
- Recompute: median 15 s, maximum 1,772 s.
- Doc (`people-emitter-delta/design.md`): one messaging sync re-derived about
  36,000 claims to report about 50 changed rows, none identity-relevant. Mail
  connections were 80 to 92% of collection time because they re-read every
  message envelope.
- Doc (`recompute-cost-assessment.md`): of a 56 s derivation, identity was about
  3 s and union-find 0.02 s. The rest was reading and writing objects and files.

**Sizes, live:** about 6,400 identifier values, 11% held by more than one
record, one held by about 120. Joining on every shared value gives about 9,500
components with a largest of about 120; ignoring values with more than 20
holders gives a largest of 18. This ignores today's gates, so it is an upper
estimate. Doc: two installs in September had largest components of 36 and 17.
**There is no giant component.** Arrival rate, live: about 660 to 1,900 new
claims a month since August, so 30 to 60 a day. Recorded identity statements on
that instance: about 300 lines in total.

### What went wrong, and the requirement it gives

| Failure | Evidence | Requirement |
| --- | --- | --- |
| Over-triggering by observation data | 128 of 200 runs had an empty change | R1. Counters and "last seen" are not inputs to identity |
| Over-triggering by code or cache changes | `proportional-updates`: a hash of all library code invalidated People; hours of work after an update | R2. Freshness is about content. New code marks results stale and rebuilds in the background |
| Whole-store cost for a small change | 196 s per changed record; about 27,000 file writes per full derivation | R3. Work proportional to touched groups |
| Readers blocked by a writer | `people-recompute-resilience`: "being updated" for 3 h 40 min; worst run 14,206 s | R4. Readers see the last commit |
| Lost progress | memo in process memory; a restart paid twice (about 31 min) | R5. Durable cursors and markers |
| Unstable ids | live: 8% of the person files are forwarded and 2% retired | R6. Merges and splits rewrite nothing |
| Dependence on arrival order | import before or after an introduction gave different persons | R7. The result is a function of the rows |
| Hidden global inputs | the first scoped design read global state in 6 places, 3 of which corrupted data (`archive/people-incremental-recompute`) | R8. The engine, not the author, derives what depends on what |
| Question growth | 4 times the population gave 11 times the decisions, from same-name pairs | R9. Ask per group, never per pair |
| Questions that return | dismissals tied to cluster ids | R10. Key an answer by the evidence it was about |
| Wrong emptiness | an emitter that returns nothing looked like a deletion | R11. Only a complete snapshot may remove claims |
| Conclusions from absence | "only one person has this first name" is wrong after a second one arrives | R12. Record what was searched, not only what was cited |

R3, R4, R5 and R8 are what the new runtime does by design: derived relations
updated in the commit in proportion to changed rows (VIEW-19, 20, 36), and a
dependency set checked by the verifier (VIEW-32). `Kept<T>` is in the compiler
(`table.rs:154`), with incremental forms for row-local transformations and
indexed joins (`exec/src/kept/mod.rs:1`).

## 4. A general claims pipeline

### The two formats

| Field | People claim (`canonical/people/claims.py:94`) | Wants claim (`moments/artifact_write.py:150`) | Common format needs |
| --- | --- | --- | --- |
| Subject | `personRef`: source, account, record id | The record it sits in | A reference to one subject row |
| Predicate | `fieldId`, closed list | `kind`, free text; `tie.relation`, 18 fixed | A vocabulary relation: name, single or many values, whether "former" is meaningful |
| Value | Normalized string | Text up to 2,000 characters; `tie` object | A string or a reference. Text is display only |
| Denial | Separate edit kinds | None | "is not" as a first-class form |
| Source | `sourceSystem`, one representative ref | Up to 20 sources with revision | Support rows: source, revision, passage digest |
| Evidence kind | `sourceEvidenceKind` | None | On the support row, so copies do not count as independent |
| Counts, last seen | On the claim | None | A separate relation no rule reads (R1) |
| Valid time | `validity` specified for some fields | None | Optional from, to, and current, former or unknown |
| Stated time | `firstObservedAt` | `statedAt` | Both |
| Integrity | `trust`: owner, observed, derived | owner, trusted (not built), unscreened | The row's integrity label. Never a field a writer fills |
| Confidence | Number | None | Drop. Nobody calibrated it |
| Label | None; facet logic is elsewhere | `scope` | The row's label |
| Supersession | Snapshot replace; revoke records | `replaces`, `beside`, `supersededBy` on the old row | A separate row by the new issuer. An issuer cannot change another's statement (DATA-57) |
| Retraction | Revoke by id | `retracted` | A withdrawal row; the claim stays |
| Depends on | None | `links: restsOn` | Rows naming the base claims, flattened when written |
| Identity key | Content hash of the natural key | Minted id | Minted row id, plus an indexed natural key |

Live wants store: about 1,500 records; about 1,300 claims, a third of them
standing, all `unscreened`; 88% have the kind `notes`; 3% are ties; no claim has
a `restsOn` link. Two consequences:

- Most of today's wants claims are prose and cannot be checked for
  contradiction. The pipeline starts working only where writers produce a
  predicate and a value.
- One claim cites about 11 sources on average, and one source is cited by up to
  about 250 claims. Waking every claim whose source moved would reproduce the
  over-triggering problem.

Illustrative rows (not compiled):

```ts
interface Subject { kind: "record" | "identifier" | "page"; key: string }
interface Predicate { name: string; single: boolean }
interface Claim {
  subject: Subject; predicate: Predicate;
  value: string; object?: Subject;
  says: "is" | "is not"; from?: string; to?: string;
}
interface Support { claim: Claim; source: string; revision: string; passage: string }
interface RestsOn { claim: Claim; base: Claim }   // leaves only, flattened
interface Withdrawal { claim: Claim; replacedBy?: Claim }
interface Seen { claim: Claim; last: number; count: number }  // no rule reads this
```

One `Subject` relation is needed because a reference column names its target
relation (DATA-46).

### Operations

| Operation | Trigger | Breadth | Cost class | Bound | Stops when |
| --- | --- | --- | --- | --- | --- |
| Ingest | Source event or complete snapshot | One account's changed records | Index lookup per record | Per batch | The content digest is unchanged |
| Normalize | The ingest commit | One claim | Pure function | Same commit | Always one step |
| Resolve identity | Change in links, cuts or "shared" | The touched groups | **Component recompute** | Same commit, up to a node limit | The group is one, contested, or over the limit |
| Derive | Change in base claims | One subject | Small join | Same commit | Fixed number of joins |
| Detect contradiction | New standing claim on a single-valued predicate | One (group, predicate) | Small join | Same commit | Values agree, or one side is withdrawn |
| Choose current value | Same | One (group, predicate) | First row by index | At read | Always |
| Re-check on changed evidence | A source revision moved | Claims citing it (up to about 250 live) | Digest comparison; then a small model call | Local comparison always; model within a daily budget | The cited passage is still present |
| Retract with dependents | Withdrawal or lost support | Claims resting on it | Small join | Same commit | One level, because leaves are flattened |
| Expand | New claim about a subject that matters | One subject's claims and a search | **Model call** | Daily budget; once per evidence digest | Nothing new found, which is recorded; or depth 1 reached |
| Resolve a contradiction | A contradiction row stays after a delay | Its claims and passages | **Model call** | Once per set of claims | It writes a proposal or "both stand" |
| Ask the person | An open contradiction that changes something they will see | One group | Screen space | One waiting question per person | Answered, dismissed for this evidence, or settled |

Ingest is a handler; the next five rows and retraction are views. For re-checks,
`fact-citations/design.md` reports 917 recheck jobs on one production instance,
of which 88 led to a revision. It proposes to stop most of the others by testing
whether the cited passage is still in the new text. That test needs no model.

### Making it stop

Four rules, all inference from the failures above:

1. **A derived claim is never evidence for the same operation.**
   `people-understanding/design.md` §5 says it for people. Expansion reads only
   claims that rest on outside sources, so its depth is 1. The engine's chain
   limit (VIEW-70) is a fallback, not the design.
2. **Work is keyed by an evidence digest** that covers what was examined,
   including empty searches (R12).
3. **"Found nothing" is a row,** so the same evidence is not paid for twice.
4. **Results are written against the state they read.** If the digest moved
   while the model ran, the result is kept as history and the new key runs.

In the present language, the contradiction and the bounded request look like
this (illustrative, not compiled):

```ts
const clashes: Kept<Clash[]> = standing.flatMap((a) =>
  standing.filter((b) =>
    b.person === a.person && b.predicate === a.predicate &&
    b.value !== a.value && a.predicate.single && before(a, b))
    .map((b) => ({ a, b, evidence: digest(a, b) })));

const verdicts = clashes.map((c) =>
  agent<Verdict>({
    prompt: "Read both passages. Which stands, or do both?",
    inputs: { a: c.a, b: c.b },
    tools: ["read_source"],
    key: c.evidence,          // the same evidence never runs twice
  }));
```

What is missing in it: a delay so that a burst settles first, a daily limit, an
order of importance when the limit is reached, and the group (`a.person`).

There is also a question of whose run it is. `agent` runs as the writer whose
commit made the request (LANG-137, VIEW-90), and a request waits until a harness
holds that principal's delegation (EFFECT-62). If an importer writes claims
under its own principal, the run waits until a harness holds a delegation from
that principal. Where the owner should be the requester, importers must write
under a delegation from the owner, or the language needs a way to name a
standing requester.

### Is it "too reactive"?

For one owner, no. Live rates are about 40 identity-relevant record changes a
day and about 6 to 110 new wants claims a day over the last week. The view work
is negligible at that rate. The expensive part is model calls, and there the
number of triggers must be separated from the number of runs: **views compute
what is owed; a budgeted queue decides what runs.** The owner can then query the
backlog.

## 5. Identity

**What each design does**

| | Today | `people-rearchitecture` D2 | Backbone proposal |
| --- | --- | --- | --- |
| Name of a person | Entity id and handle | One opaque key | None. Any member names it |
| Merge | Larger set survives, other forwards | Older key survives, other forwards | Nothing |
| Split | Largest prior set keeps the id; may be ambiguous | Key follows its representative record | Each member keeps its own meaning |
| Reference held elsewhere | Resolved through forwarding | Resolved through forwarding | Resolved to the member's group |
| Extra state | Tombstones, alias history | Log of keys, representatives, forwards | None |

D2's representative record and the backbone's reference are the same idea: what
the owner meant was a particular record. If references name that record
directly, the key adds only a place to hang statements, which the backbone calls
a page and creates only for people who matter. I recommend the backbone form.
(Inference: with it, R6 and R7 hold without code.)

**What the runtime offers** (specs; I did not test these):

- A row's identifier never changes and is never reused (DATA-17, DATA-65), and
  survives upgrade and restore (ADDR-4). Source records, identifiers and pages
  can be rows with stable references.
- A reference to a removed row reads as absent (DATA-15).
- The label of where a reference was found travels with it (DATA-12).

**What it lacks:**

- **No equivalence.** Two references are equal only when they name the same row
  (DATA-14). "All claims about this person" needs a join through group
  membership. That is acceptable if the platform provides the membership.
- **No keyed create.** A create always makes a new row (DATA-56), and text never
  becomes a reference (DATA-8, 9). Every writer must look up an identifier row
  before making one. One sequencer makes that safe, but if the existing row is
  not readable to the writer, it must create a second one. That is correct for
  privacy and must be expected.
- **No reverse references across spaces.** Holding a reference does not list
  what refers to it (DATA-4). "Every loom that mentions this person" needs an
  index each space maintains and exports.
- **Reassigned phone numbers.** An identifier row outlives its holder. The
  holding needs its own valid period.

A grouping operator should return **one row per member**, identified by that
member. An element of a derived collection takes its identity from its input row
(DATA-41). State attached to it then survives any regrouping.

## 6. Labels

**What the documents say.** `claims-and-facets.md` (2026-12-05), a design that
the CFC split (cfs#11030) carries out: one record per person whatever the
facets; each claim has its own label; a blocked claim is absent, with no count;
a reader gets the newest claim in a chain that it may read; contradictions
across facets are found as the owner and shown to the owner; whether a person
exists for a reader follows from where the person is placed. The backbone adds
that a roster is filtered before it is matched, so an agent working in one facet
does not learn of a conversation in another.

**What the runtime does well**

- Each claim is a statement with its issuer and label (DATA-2), kept in the
  issuer's partition if its existence is confidential (LABEL-44).
- A rule's firing carries the label of everything that triggered it (VIEW-68). A
  contradiction between a private and a public claim is therefore visible only
  to those who may read both. No author has to think of it.
- First-row and group results combine only the classes a viewer may read
  (VIEW-26, 28, 88). "The newest claim I may read" is that read in `skip` mode,
  if the claim schema permits partial aggregates (LABEL-91).
- Budgets are counted per label class (VIEW-69), so private changes cannot use
  up public work.

**Where clustering is different** (inference)

- *Edges.* If A and B are joined only by a private claim, the fact that they are
  one person is private. If two routes join them, either is enough. A label is
  the join of all contributors, not a choice between routes, so the answer
  depends on which classes are readable.
- *That much is computable.* Keep a spanning forest per class. A viewer's groups
  are the components of the union of the forests they may read. With groups of
  up to about 20 members this can be done at read time for the few people on
  screen.
- *Cuts are the problem.* A "not the same" statement, or a third holder that
  makes an identifier shared, removes a connection. A viewer who may not read it
  computes a **wrong join**. Telling them would reveal the private statement. No
  label calculation gives both.
- *Model calls mix labels.* If one batch held 20 questions from several facets,
  its 20 answers would carry all their labels. Batches must be per label class.

**Recommendation.** Compute groups once, over all evidence, at the owner's
clearance. Release to a facet only this: which of the records *already visible
there* belong together. That is a release by the owner's standing rule, and
matches the ruling that placement decides existence. It reveals one bit per pair
of visible records. It needs a CFC ruling, because the grouping may rest on
evidence the reader cannot see. Until then the operator should be strict: refuse
unless every contributing row is readable. For the owner's own view, the common
case, strict costs nothing.

## 7. What should be what

| Part | Form | Why |
| --- | --- | --- |
| Claims, support, withdrawals, vocabulary | Pattern (stored rows, verbs) | Ordinary rows; other patterns write to them |
| Gates, shared test, current value, contradictions, open questions | Pattern (views) | Joins and pure functions; the owner can read and change them |
| Grouping | **Native operator** | Not expressible as a view: no recursive operator is built |
| Phone and email normalization | Native library function | Must be identical in every writer |
| Passage-still-present test | Native library function or pure function | Runs on every source revision |
| What is owed and what runs | **Platform: budgeted queue** | Every pipeline needs it, and only the engine can enforce it |
| Same-name judgment, contradiction reading, expansion | Agent job | Needs sources and judgment. Writes proposals only |
| Applying a proposal | Owner's gesture, or a standing rule the owner filed | Integrity decides, as LABEL-46 already says for writes |
| Person page | Pattern instance, for people who matter | Holds stars, notes and layout |

### The operator

```ts
// Proposed. One output row per member.
const people: Kept<Connected<Subject>[]> = connected(links, {
  from: (l) => l.a,
  to: (l) => l.b,
  apart,                    // rows naming two members that may not meet
  first: bestReference,     // comparator that picks the representative
  limit: 64,                // members
});

interface Connected<T> {
  member: T; representative: T; size: number;
  state: "one" | "contested" | "over-limit";
}
```

- **Meaning:** by recomputation, as every view (VIEW-8). The result depends only
  on the rows, so arrival order cannot matter.
- **Added link:** merge two groups; work is their size. **Removed link:** walk
  the old group through the index. **Added cut:** test one group.
- **Contested or over the limit:** members are still listed, but no reader may
  treat them as one person.
- The limit bounds what may be *used*. It does not bound maintenance: an
  over-limit group still has to be walked when a link is removed. The caller's
  "shared" filter keeps groups small, and the plan should report the largest
  group.
- The incremental-forms table in spec 07 has a row "a recursive walk", but I
  found no such operator in the engine, compiler or plan format.

**Without any platform change:** a handler can do what `people_index/index.py`
does: apply a snapshot, walk the touched groups through indexed lookups, and
write a group column. A handler has 1,000,000 fuel plus an allowance per byte
(`exec/src/runtime/mod.rs:51`). This breaks the rule that derived data is not
written by a handler (LANG-51), and each pattern would repeat the algorithm. It
is a good prototype, and later a second implementation to test the operator
against.

### The three largest risks

1. **Changed identity decisions that reach someone.** A wrong join is cheap in a
   view and not in a sent message. Of 194 listed rule cases, 80 were ruled by
   the owner; the backbone index omits the name join that was ruled on in
   December (M5). Mitigation: the new grouping leads for display first. Send,
   share and invite keep requiring confirmed identifiers (M9), and need no guess
   from the grouping.
2. **Consumers and held references.** 145 modules, about 300 entry points, and
   rows elsewhere that hold a handle or canonical id. The move takes longer than
   the engine, and two systems will answer at the same time. Mitigation: move
   one question at a time (D8), and accept any member reference everywhere
   first.
3. **Privacy that is code today has to become labels.** About 19,500 lines on
   facets and reach encode who may see whom. If the grouping ships before the
   release ruling, either agents in a facet lose people or they learn too much.
   Mitigation: owner-only first; facet views when the ruling exists.

A fourth, smaller risk is cost: expansion should wait for budgets.

### Data to compare old and new

| Data | Where | Use |
| --- | --- | --- |
| 194 rule cases, 80 ruled and 114 observed | `tests/canonical/scenarios/people_rule_cases.json` | Ruled cases bind; observed ones are open to challenge |
| 35 scenario stores | `tests/canonical/scenarios/people_stores/` | Replay as claims |
| Scorecard: 3 corpora, 37 metrics each | `tests/people_eval/baseline.json` | Regression signal. Its own note says some labels record the engine's earlier output |
| Rule sweep on store copies | `src/bin/calibrate_people_policy.py --rule-sweep` | Which rules ever fire |
| Old and new index comparison | `src/lib/people_index_compare.py` on `main` | Agreement on a real store, as counts |
| An instance's identity statements (about 300 on the one measured) | Live store, private | The best truth available. Local use only, counts out |

Missing: labeled contradictions, and a measure of whether an expansion was
wanted.

## 8. Platform extensions needed

| # | Extension | Reason | Reduced first version |
| --- | --- | --- | --- |
| 1 | **Author-set rule limits**: runs per interval, delay after the last change, order when over the limit | `once` and `agent` have fixed constants. A generation can set `maxRequests`, but per interval of the sink's binding (`lower/effects.rs:379`). Model work needs "20 a day, most important first" | An options argument on `once` and `agent`: `{ perDay, settleMs }`. Over the limit reads as "waiting" |
| 2 | **Schedule trigger from the language** | The plan format and verifier have one (`verify/src/plan/effects.rs:310`); the compiler emits only change and demand triggers. Needed for reconciliation passes, delayed questions and expiring facts | `every(period, verb)` for a verb of the instance |
| 3 | **`connected()`** | Transitive sameness cannot be a view. Also serves threads, duplicate records and households | Recompute the touched group in the commit; strict labels; one relation of links; limit 64 |
| 4 | **Work queue as a documented pattern over 1 and 2** | Every pipeline here needs owed, running, done, found nothing | A library module: rows keyed by (subject, operation, evidence digest). No engine change |
| 5 | **Evidence digest and passage test** | Stops most re-checks without a model | Two library functions: a digest over chosen fields of rows, and "does this passage occur in this text" |
| 6 | **Find-or-create by natural key** | Identifier rows must be unique per visible class, and every importer needs it | A handler helper that compiles to an indexed lookup and a create |
| 7 | **Owner's standing rules**: accept proposals, and be the requester of background runs | Agents may only propose, and a run needs a principal with a harness | A stored grant naming a proposer's plan and a predicate; importers write under the owner's delegation |
| 8 | **Release of grouping to a facet** (CFC ruling) | Section 6 | Owner-only reads until ruled |
| 9 | **Preview of a changed rule set** | Requirement M13: show which persons would divide or join before applying a new rule | Run the new plan on a copy of the space and compare the `Connected` rows |
| 10 | **Exported reverse index across spaces** | "Everything that refers to this person" stops at the space boundary | Each space exports (identifier, row) for one relation; the home space unions the mirrors |

Order: 1, 2 and 5 first; the wants engine and importers need them too. 3 can be
prototyped as a handler while the owner settles the choice in section 5. 8 needs
the CFC specification first.

## Not checked

- Nothing here was compiled or run on the engine. Example code is illustrative.
- Whether a rule whose query reads two columns is triggered by a write to a
  third column of the same row. VIEW-35 speaks of key ranges. If it is, a
  separate `Seen` relation is required and not only advisable.
- I found the incremental join form for `Kept<T>` in code, but did not confirm
  that it covers a self-join with an inequality such as `clashes`.
- The CFC position on alternative ("any of") clauses beyond what
  `claims-and-facets.md` reports.
- Live component sizes ignore today's trust and kind gates.
