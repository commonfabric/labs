---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "How the CFS intention engine worked on 2026-12-22, and what a thin version needed."
---

# The wants engine: what it does today, and what a thin version needs

Read on 2026-12-22 at cfs `3171f5f593` (`row-runtime`), cfs `origin/main`
`4c86e0777e`, labs `c0eef4fdc2`. "Measured" means counted by me, read-only, on
one production instance for the seven days 2026-12-15 to 12-21. "Recorded" means
stated by a document or code comment. Paths are under cfs `src/lib/` unless they
say otherwise. `WEU/` is `docs/development/projects/wants-engine-unification/`.
Counts of messages, wants, records and claims are rounded, and costs are given
as shares.

## Conclusion

1. **Most of the cost is the engine waking itself, not messages arriving.** Of
   the completed brief runs in the week, 80% were started by the engine
   to re-check cards it already had, and 65% of those wrote no card. Self-checks
   were 66% of my cost estimate. Briefs for arriving messages were 13%, and the
   cheap read of every arrival was 0.5%.
2. **The engine already contains, by hand, the admission control that broad
   reactivity needs.** It has served-set digests, cheap gates before expensive
   calls, a commonness cut-off, minimum intervals, retry limits and a daily
   spending limit. Most were added after a measured case of over-triggering. The
   platform needs their general form.
3. **The most useful extension is a rule over rows changed since a cursor**,
   with a batch limit, a minimum interval, latest-state semantics and a
   scheduled wake. Without it, this engine cannot be a set of patterns.
4. **The second is a dependency on what was actually read.** A judgment should
   become stale when a passage it used changes, not when any row it could see
   changes. No label gives this.
5. **CFC replaces the enforcement code and not the judgment code.** Stores,
   journals, read receipts, release comparison and grant checks can go. Triage,
   reading a want's stance, deciding which want covers a fact, identity of
   things, weighing and evaluation stay. The draft CFC §13.14 (specs#84, open)
   already draws this line in detail and should be the starting point.
6. **Two facts block "CFC all the way" now.** A Fabric write by the harness
   cannot carry the run's label (AGENT-29 says so), and `agent()` has no sink in
   a stock deployment (report [01](01-engine-and-server.md), section 1).
7. **The one label of a whole run is too coarse for this engine.** A brief reads
   mail, calendar, people and the web, and then writes several cards and claims.
   Each needs the label of what it rests on. That takes either separate runs or
   a trusted step that checks a citation.
8. **Search is the engine's main tool**: 79% of briefs ran it, about four times
   each. Only 8% asked for records by name.
9. **This instance has almost no typed asks.** The figures here describe the
   arrival lane.

## 1. Where the engine stands

**The rename.** I found no commit that renames the engine on `origin/main` or a
remote branch. Two modules (`loom_page_intentions.py`,
`loom_intention_delivery.py`) already use "intention" for other things, and CFC
uses `IntentEvent` and `IntentOnce` for evidence that a person meant an act.

**Size.** About 122,000 lines of Python: `moments/` 96,000, `wants_ledger/`
15,000, `wants/` 11,000. The harness adapters, shared with chat, add 20,000.

**`row-runtime` against `main`.** The branch leaves the engine in Python over
JSON files and SQLite. It changes three things: the adapters to the Rust harness
(`harness_control.py`, `agent_worker.py`), the pattern build for compiled
patterns, and the display of suggestions (`cf-loom-resources`,
`cf-suggestions-home`). Wants, records, cards and the ledger are not on rows.
Changes on `main` that matter to a design (merge base 2026-12-17):

| Change on `main` | Why it matters |
| --- | --- |
| #13319, #13416: the brief of an arrival writes the pages of the wants it wakes and settles them itself, in place of a separate audit job | The two lanes are becoming one kind of job |
| #13409: an arrival is compared with at most 256 siblings of its own stream, not the mailbox | A scan of 360,000 vectors per arrival was too much. Such comparisons need a bounded candidate set |
| #13173: a model reads which acts a want's words ask for, in place of a verb list | The reading of a want is a model step with a stored result |
| #13446: no want's authority writes to Google; a draft waits for Confirm | Matches the CFC rule for a held act |

## 2. The loop

### An arriving message

Sizes and times are measured medians.

| Stage | Trigger | Reads | Model call | Writes | Repeat control |
| --- | --- | --- | --- | --- | --- |
| Intake (`moments/intake.py`) | Connector signals "arrived"; the worker wakes | Connector stores | None | `intake.json` (24 MB) | Signals of one kind merge while a cycle runs (`host.py`, `changed`) |
| Free step (`wants_ledger/loop.py`) | Each signal, window edge, day start, due wake, need, or self-check | Wants, situation, ties | None | `served` row in `ledger.jsonl` | Keys of the eligible wants are compared with the set last served for that anchor; only a gain runs work |
| Quiet rule (`loop_host.py:1859`, `why_read`) | Each automated mail | Sender class, ties, wants, calendar | None | "Held" on record | Code decides that the mail is not read: about 20 to 280 a day |
| Triage | Up to 50 related pieces | Matters nearby, wants shortlist | gpt-6-luna, 14,000 tokens, 7 s | Bearings per want | One read per piece, unless a label changes |
| Brief (`brief_host.py`, `brief_runner.py`) | A gain | Handed 109 KB, then 6 tool calls | Large model, 448,000 input tokens over 6 turns, 77% cached; 2 min, 90th percentile 5.5 min | Nothing during the run | At most 3 in parallel; refused if its basis moved, 3 tries |
| Admission (`wants_ledger/brief.py:1428`) | Brief's answer | Receipts, wants, basis | One correction or finishing call where refused, 132,000 tokens | Cards, claims, needs, one transaction | A refused entry is dropped after one correction |
| Selection (`selection_host.py`) | The card set changed | Up to 60 cards | 38,000 tokens, 56 s | Order and what leads | Digest of the set |

### A typed ask

| Stage | What happens | Source |
| --- | --- | --- |
| Filing | `wants.file` stores the words. With `now` it starts work at once; without it the want wakes the loop | `wants/doors.py`, `wants/verbs.py` |
| Free step | The same code, with the want as trigger. About 20 ms on a synthetic 18 MB ledger (recorded, `WEU/status.md` B1) | `loop.py` |
| Context | Up to 6 KB of brief: nearby matters, records, the page in view | `wants/handover.py` |
| Job | A `carry` job, up to 24 turns, with the tools its profile grants. It writes pages and records during the run | `runner_job_kinds.py` |
| Check | A `wants-audit` job, one turn, no tools: landed, deferred or ready. `ready` restarts at most three times | `wants/assessing.py`, `resuming.py` |
| Waits | `deferred` stores a wake time or a condition | `wants/waits.py`, `continuation_store.py` |
| Cards | Result entries become cards and are weighed with the rest | `moments/ask_items.py` |

### Volume and cost

Measured, week of 2026-12-15:

| Quantity | Value |
| --- | --- |
| Signals | About 4,500 (about 650 a day): 66% mail in, 9% GitHub, the rest chat and other |
| Completed brief runs: self-check / arrival / other | 80% / 14% / 6% |
| Of the self-checks and the arrivals, wrote at least one card (new or revised) | 35% / 44% |
| The same, counting only answers that the host accepted | 38% / 67% |
| Wrote a card, for each kind of self-check separately: revisit / card-to-card / recheck | 30% / 46% / 32% |
| Wants held | About 3,300, of which about 500 live: 97% derived, 3% stated or inferred |
| Live cards | About 50, about 30 KB each. `items.json` is 29 MB and is rewritten whole |
| Runs with a recorded cost, from the instance's own file | The busiest day took 26% of the week's spend |

My estimate of where it goes uses completed jobs at list prices without the
long-context rate. Its total is 12% above the total in the instance's own file;
I did not reconcile the two.

| Work | Share |
| --- | --- |
| Self-checks (briefs and their finishing calls): revisit 23%, recheck 22%, card-to-card 20%, other 0.3% | 66% |
| Briefs for arrivals | 13% |
| An evaluation replay that ran that week | 8% |
| Pattern ideas, judge, build | 6% |
| Selection and facts checks | 4% |
| Needs, windows, day start, startup | 3% |
| Triage | 0.5% |

"Wrote no card" is not proof of waste: I did not count which of those briefs
wrote a claim, and confirming a card has some value.

**A fault on the live service.** From 2026-12-17 to 12-21 the model provider
refused many briefs within a second, up to 70% of a day's brief attempts.
The records name no cause. The refused inputs were larger (median 245 KB against
109 KB), so a size or quota limit is possible.

### How repeats are prevented, and what taught them to

| Mechanism | Added because (recorded in the code comment) |
| --- | --- |
| Served set per anchor (`served.py`, 221 lines) | Vision §5: work runs only when there is something new to serve |
| Revisit gate "is anything newer in this matter" (`loop_host.py:1177`) | 404 of 420 repeat looks said the card already covered it, at 287,000 tokens each |
| Unjudged looks once a day (`UNJUDGED_AFTER`) | 146 of 208 revisits ran because the gate had no answer; 12 cards took 113 of them |
| Passage check, then a 2,800-token facts read (`loop_host.py:945`) | 26 good cards were withdrawn because a source changed in a part they did not use |
| A source cited by over a tenth of cards is no relation (`loop_host.py:1478`) | 436 of 553 card pairs shared only the profile file, and none of those changed a card |
| A `wants` change stops nothing in flight (`host.py`, `changed`) | Cycles were cut and restarted for 16 hours and never finished |
| Daily spending limit: past it, only briefs for arrivals run (`preparation_ceiling.py`) | One day used far more than usual within a few hours |

The gates cut volume, but what remains is still the largest cost. All
self-checks came from a few dozen anchors, each run many times. Those that wrote
no card were about 37% of the estimated cost.

## 3. The pattern generation pipeline

| Step | Where | Uses | State | Cost (measured) |
| --- | --- | --- | --- | --- |
| Idea | Preparation job, no tools | Record, its sources, nearby published patterns | `idea` on the record | 60,000 tokens, 35 s |
| Judge | Preparation job, no tools | Ideas, patterns, artifacts | `form`: page, built, failed | 13,000 tokens, 17 s |
| Build | `pattern-build` job in a sandbox, up to 120 turns | Foundation files, `cf check`, `cf test`, a preview in a disposable space, screenshots | Slot in `artifacts/programs/`, `build` on the record | 4.7 million tokens (93% cached), 33 min; 90th percentile 84 min |
| Verify and place | Host, `pattern_contract/publication.py` | File limits, sums, repeat of the checks | Source, then an instance in the matter's home | Not measured |
| Keep current | One call without tools names verb calls; the host runs them (`pattern_updates.py`) | Before and after of the record | Journal on the record | One in the week |
| Publish | Pattern index service, with a privacy pass | Deployed source | Outside service | Plan of 2026-11-15; not measured |

Of about 1,500 records, 12% have a built pattern, 1%
failed, 38% are pages and 49% have no verdict.

The model's loop of editing, checking and looking takes the time. On the
runtime, plan verification replaces most publication checks, a preview is a
scratch instance, and "keep current" is an agent that calls the pattern's verbs.
The build itself remains a sandboxed coding job.

A build costs about as much as five briefs and serves one matter.
`artifacts-in-the-fabric.md` recorded that 95% of records are last written
within a day. Reuse of a published pattern is therefore worth more than a faster
build. It depends on search across patterns, which the runtime does not serve
yet (report [08](08-search.md)).

## 4. Records and claims

### What is built

A record is a row for one matter, person or thing. A claim is one statement on
it, in prose. A8 moved both to SQLite in December (21 MB, 14 tables). A claim
has its text, sources with revision and coverage, the want it belongs to,
author, time, an integrity level (`owner`, `trusted`, `unscreened`) and what it
replaces or disputes (`WEU/artifacts.md` A1a).

Measured: about 1,500 records, about 130 of them touched in the week. About
1,300 claims on about 320 records, at most 30 on one. A third are standing and
two thirds were replaced. **All are `unscreened`.** About 14,000 source
citations and only about 160 links. Claims are few and often replaced so far, so
a claims pipeline has little data to test on.

By comparison, run records take 13 GB, the job store 7 GB and the ledger 371 MB.

### The plan's steps, on the new runtime

The plan is `docs/development/proposals/artifacts-in-the-fabric.md`, with
`WEU/records-in-sqlite.md`, `references-and-identity.md` and
`claims-and-facets.md`.

| Step in the plan | Effect of the new runtime | Why |
| --- | --- | --- |
| Records and claims as SQLite tables, then cells | **Easier** | Rows with indexes and one transaction per event are what the runtime stores. The SQLite schema maps almost directly |
| A label for each claim (`claims-and-facets.md` 4.2) | **Easier to store, unclear to enforce** | Rows carry labels. But the design combines labels and chooses a default in other ways than CFC does. The document lists both as departures. The owner has to decide before claims move |
| Projection to the file system for search | **Obsolete** | Replace with declared searchable views |
| Private space per person, a space per extracted matter | **Harder to judge** | A query across many spaces is the weak point. One space for the owner's claims, and a new space only on sharing, fits the runtime better |
| References stored as written, resolved per reader (`references-and-identity.md` 2.3) | **Unchanged** | Resolution is a query plus judgment about sameness |
| "What refers to this" | **Easier in one space, missing across spaces** | An index on the link's target serves one space; I found nothing across spaces |
| Find before write | **Unchanged** | It is retrieval followed by a model's identity choice |
| Corrections protected by integrity | **Easier** | A write rule can refuse a change to an owner's claim by a job. How integrity decays is still open |
| Separate claims piece and visible piece; derived instances (series, roll-ups) | **Easier** | Two instances with a reference; derived views in one space |
| Specification kept on the instance, `getsrc` and `setsrc` | **Obsolete** | Releases and following (module 25) |
| Contradiction found by "another process" | **Unchanged and still undesigned** | `proposals/claim-upkeep.md`, on an unmerged proposal branch, is the only design. In it the claim's own want re-checks the claim, and everything else becomes a card |
| Limit of about 2,000 records a space (`watershed-runtime/plan.md` R3) | **Needs a new measurement** | It predates the December server work |

A change to a source concerns every record that cites it. Recorded: 18% of about
4,800 sources are cited by more than one record, a modest fan-out.

## 5. The machinery around the harness

Lines are measured by group. The equivalents are specified mechanisms; section 9
says which are not served.

| Mechanism | Lines | Protects | CFC or runtime equivalent | Verdict |
| --- | --- | --- | --- | --- |
| Read receipts and evidence (`evidence.py`, `preparation_reader.py`, `read_child.py`, grants) | 5,000 | An entry cites only what was read; how much was read | Run journal and labels. §13.14 (WD11) accepts the label as the receipt for source and revision, but **how much was read has no field** | Delete about 80% once coverage exists |
| JSON and SQLite stores, transactions, recovery, ledger projection | 7,400 | Atomic writes, replay | Rows, events, derived views | Delete |
| Task role `context`: a brief may only read | config | Separates reading from acting | Direct-command evidence for non-read calls (AGENT-30) | Keep the idea, move it to the harness |
| Admission of an answer: about 35 refusals | 3,100 | See the next table | Partly | Split |
| Authority and acts (`authority.py`, `item_acts.py`, `act_host.py`) | 6,000 | Only a want's words or a tap sends anything | Trusted gestures, required integrity at the sink, and the `WantDelegation` grant proposed in §13.14 | Delete the checking, keep the act forms and the reading of the words |
| Release by stance (`release.py`, told rows) | 700 | Writing private facts into a shared loom | Flow check at the space boundary. **Which want covers a fact** is judgment | Delete the comparison, keep the reading |
| Holds, leases, idempotency, resumption | not counted alone | One start per piece of work | `once` and `agent` keys, request leases | Delete |
| Served set and free step | 2,500 | Work runs only on a gain | Derived views and keyed rules | Shrinks to a few views |
| Trigger scheduling (`loop_host.py`, intake) | 5,400 | Order, limits, self-checks | Rules, once section 9 exists | Shrinks; the gates' rules stay |
| Waits | 3,900 | A want continues when its answer comes | Rows, a rule, a scheduled wake | Shrinks |
| Shapers (`pattern_shapers.py`) | 180 | A standing preference reaches pattern code | None; it is prompt input | Keep |
| Find before write (`artifact_find.py`, ties, links) | 2,000 | No second record for one matter | None | Keep as search plus judgment |
| Trust by corroboration (`trust_host.py`, `trust.py`) | 900 | Which streams tell the truth | CFC holds the resulting integrity. Deciding it is judgment | Keep |
| Budgets, daily limit, prices | 1,000 | Spending | VIEW-69 and EFFECT-29 bound a rule or a call site. No person-wide budget with priorities | Move to the platform |
| Evaluation (`bar*.py`, `replay.py`, `eval_*.py`) | 6,900 | Knowing whether a change helped | None | Keep; needs platform help |

The admission rules show the line between the two kinds:

| A label or a grant can decide | Only the engine can decide |
| --- | --- |
| Was this source read in this run? | Does the cited passage support the sentence? |
| May this act go out under this want or tap? | Did the person's words name this act? |
| May this text be shown in this space? | Is this fact covered by what the person wanted shared? |
| Is the recipient an address from the person's records? | Is it the right person? |
| May this job change a line the person wrote? | Does this line contradict it? |
| Has the basis moved since the run began? | Does the move matter? |
| Is the owning want live and explicit? | Is the trigger for this want? |

Two cautions:

- **A label is an upper bound.** `WEU/reads-on-record.md` separates the journal
  (everything that could have influenced an entry) from the citation (what it
  rests on). Admission needs both. If one run writes five cards, the run label
  gives all five the join. A Work card then becomes unreadable in Work because
  the run also read a family mail.
- **The owner stopped one step of the read accounting (M1) and deferred another
  (D3b) to the full CFC split** (`WEU/status.md`, 2026-12-06). M2 and M4 are
  marked "nothing consumes it yet". Do not port them.

## 6. The tools given to a job

The registry has 490 commands: 320 write, 126 read, 44 external. A brief gets
14, all read-only. A typed ask gets those its profile grants.

| Tool | Target now | On rows? | What replaces it |
| --- | --- | --- | --- |
| `preparation.source`, `source.read` | Connector stores, files | Mail, chat, GitHub and Readwise are copied to rows on the branch (report [06](06-importer-operations.md), section 4) | A view by reference, with a page parameter |
| `search.query`, `preparation.search` | Retrieval index, mail bodies, connectors | No | A platform search view (section 7) |
| `preparation.near` | Neighbor index (248 MB) | No | Same, with vectors |
| `web_search`, `web_page`, `web_fetch` | Network | Stays outside | Harness tool; the query is a release |
| `calendar.*`, `preparation.calendar` | Calendar mirrors, Google | Apple Calendar only, as far as I found | View; `propose` becomes a proposal row |
| `person.*`, `people.draft` | People store, SQLite | No | Views and verbs of the claims instances |
| `artifact.find/write/spec` | Records in SQLite | No | Search plus two verbs of a matter |
| `page.*` | Markdown files | Not found on the branch | Verbs of a page pattern |
| `loom.*` | Loom store | In progress on the branch | Instance views and verbs |
| `wants.recent/checkpoint/file` | JSON ledger | No | Views and verbs of the wants pattern |
| `preparation.widen-wants` | Wants outside the shortlist | No | A view. It ran in 72% of briefs, so the shortlist may be too small |
| `check-preparation` | Dry run of admission | n/a | A verb's check-only mode |
| `call_verb`, `read_value`, `describe_handle` | Fabric | Yes | Already the general form |
| Shell, files, images, subagents, browser | Sandbox | Stays outside | Harness tools |

Shares of the calls that briefs made in the week: `source` 38% (11% of them
failed), `search` 24%, `web_page` 8% (48% of them failed), `widen-wants` 8%,
`check`, `web_search`, `calendar` and `person` 4% each, `near` 3%, `page` 2%,
and `find-artifacts` under 1%.

Two consequences:

- **About three quarters of the calls are reads of the person's own data** that
  a view with parameters can serve. One query program could search, read the
  results and read the calendar in one turn. A brief has a median of 6 turns,
  and each turn sends the whole context again.
- **A brief writes nothing until its last answer.** The owner ruled on
  2026-12-13 that briefs should update records during the run because "it would
  be much cheaper" (`WEU/one-job-per-arrival.md`). Verbs on matters allow that,
  if each write carries the run's label.

## 7. Search

| Use | Over | How often | Ranking |
| --- | --- | --- | --- |
| Brief: `search` | About 150,000 items: mail, files, chat, calendar, looms, records | 79% of briefs, about four calls each | Lexical and vector lists merged by rank; four lanes |
| Triage: neighbors of each arrival | Matters and the person's own side; on `main` also 256 siblings of the stream | Every arrival | Merged by rank, then a cosine floor |
| Brief: `near` | Same index | 619 calls, 347 briefs | Same |
| Revisit gate: newer in this matter | Threads and near messages since a time | Up to 16 a cycle | Any hit counts |
| Find before write | Records by shared source, person, home, then words | Before each brief and write | Fixed order, 12 at most |
| Pattern offers | Published patterns | Each idea call | Vector |

The neighbor query on every arrival and the revisit gate are **standing
questions**: tell me when something new is close to this matter. Report
[08](08-search.md) finds that nothing in the runtime serves standing queries,
and suggests indexing the questions and searching them with the new row. Here
that means one search per arrival over about 500 live wants and 1,500 matters,
in place of one search per matter per interval. It would replace most of the
revisit clock.

## 8. A thin version on the runtime

### Instances and relations

| Instance | Relations | Derived |
| --- | --- | --- |
| Wants, one in the person's home space | `Want` (words, reading, scope clauses, owner chain), `Delegation`, `Wait` | Eligible wants for a trigger |
| Situation | `Entry` (declared, scheduled, observed, inferred), windows | Current reading |
| Matters: records and claims, one instance | `Matter`, `Claim`, `ClaimSource`, `Link`, `Dispute` | Page, open questions, what cites a source |
| Attention | `Card`, `Disposition`, `Selection` | What is shown now |
| Work | `Bearing` (trigger, want, line), `Served`, `Request` | What is owed a run |

Arrivals stay in the importers' instances, and the engine reads their changes by
cursor.

### Rules

This is a sketch. `onChanged`, `wakeAt` and `spend` do not exist.
`generateObject` and `agent` do, but as values in a view and not awaited as
here.

```text
// 1. Cheap reading of arrivals, in related batches.
onChanged(mail.arrived, { group: "thread", maxRows: 50, quiet: "20s" },
  async (rows) => {
    const read = rows.filter((r) => mayMatter(r, wants, ties));   // code, no model
    const near = search(liveMatters, read.map(textOf), { limit: 8 });
    const lines = await generateObject<Bearing[]>({
      model: "small", context: { read, near, wants: shortlist(read) },
    });
    bearings.addAll(lines);          // one row per trigger and want
  });

// 2. One run per matter, for its latest state.
matters.map((m) => {
  const owed = unserved(m);          // bearings and stale claims, by digest
  agent<BriefResult>(owed.length === 0 ? undefined : {
    profile: "brief",
    prompt: BRIEF,
    inputs: { matter: m, owed, wants: wantsFor(m) },
    tools: ["search", "read", "matter.writeClaim", "attention.offer", "wants.need"],
    key: digest(owed),
    // needed: spend("preparation", { priority: owed.some(isArrival) ? 1 : 3 })
  });
});

// 3. A cited passage changed: ask a small question first.
onChanged(claimSources.whereReadPassageMoved, { maxRows: 20 }, askWhetherItStillHolds);

// 4. A want with a time.
wakeAt(wait.due, wants.resume);
```

Notes:

- `agent()` is keyed, and a later change under the same key starts no second run
  (LANG-137). A digest key gives one run per state. Without an interval, five
  messages in a minute give five runs. The interval (EFFECT-26) is specified,
  but the server passes zero.
- The free step is a good fit for a derived view. It is pure, it uses no model,
  and it compares a set of keys. "Eligible wants" must be a view with the
  trigger as a parameter. A stored join of wants and arrivals would be about 500
  × 650 rows a day, nearly all useless.
- Weighing is one call over at most 60 cards (83 KB), not a value per card. It
  needs latest-state mode and an interval.

### Where plain rules would over-trigger

| Input | What moves | What should run |
| --- | --- | --- |
| A card depends on the owner's profile page | Any edit | Nothing, unless a read passage moved |
| A matter's own claims are inputs to its brief | The brief's own write | Nothing. The rule must exclude its own effect |
| Two matters cite one calendar event | Each wakes the other | One fold, at most once per pair |
| A want is edited | Every matter | Matters it bears on, spread over time, below arrivals in priority |
| A new prompt or model | Everything | Nothing, unless asked |

The second row is a cycle through a model, so it does not settle by itself. The
hop limit (VIEW-70, 32) would stop it after 32 paid runs.

### The hard parts

1. **Cheap and costly stages.** A triage read costs about 1/300 of a brief and
   decides whether the brief runs. A strict gate loses things silently and a
   loose one costs money. The split was tuned with replays on one instance's
   data. The platform can offer gate-then-run but not the threshold.
2. **Judging across the whole moment.** Vision §5 wants one run per trigger that
   sees all wants it serves, and §7 a weighing with the last word over
   everything. Both cross matters. One agent per matter is cheaper, and misses
   that two matters fall on the same evening. Card-to-card wakes exist for that
   reason. They cost 20% of the week and have the best yield of the self-checks.
3. **What a run may see and what it writes.** See the first caution of
   section 5 above. A brief split into a reading run per source with a small
   typed result (the CFC judge) and a writing run has narrower labels but costs
   more turns. Try this on recorded briefs before choosing.
4. **Identity.** Whether a message belongs to an existing matter is decided at
   triage, at find-before-write and at folds. Wrong answers make duplicates,
   which later cost self-checks. Only good search and a cheap merge help.
5. **Evaluation.** The engine is tuned by replaying recorded weeks with a
   changed prompt or rule, and by a person's ratings. On the runtime that needs
   a copy of a space at a past point, a clock set by the caller, model requests
   answered from a record, and a comparison of two runs. Today's 6,900 lines are
   bound to the Python stores. Without a replacement, later changes to the
   engine cannot be checked.
6. **The move itself.** Served sets and dispositions must come along, because an
   empty served set would run a brief for every live want.

### A path

1. Move records and claims to one instance, with `artifact.*` commands as its
   verbs. The Python engine keeps running and calls them. The people work needs
   this too.
2. Move wants, waits and cards. The free step becomes a view that the Python
   loop reads.
3. Give briefs verbs in place of the final answer, with run labels on writes.
4. Replace the loop with rules, one trigger class at a time, and then retire the
   Python host. Start with rechecks of claims: they have the clearest trigger, a
   cheap gate and a high cost.

I found no new engine feature that steps 1 and 2 need. They do need load tests.

## 9. Platform extensions this engine needs

Ordered by the code or cost each would remove, by my estimate from the figures
above.

| # | Extension | Removes | State today |
| --- | --- | --- | --- |
| 1 | **Rules over changed rows**: cursor, batch limit, grouping key, quiet interval, latest-state mode, self-exclusion, own-pace catch-up | Most of 5,400 lines of trigger scheduling and 2,500 of served sets; the condition for all else | Only `once`, which re-evaluates its whole query on each event. Latest-state mode is specified, not offered |
| 2 | **Dependencies on what was read**: a run's reads recorded as reference, revision and passage; a "still stands" test before anything re-runs; a small model question as an optional second gate | At most about 37% of the week's cost (self-checks without a card), and about 4,000 lines of evidence code | Not built. The older harness lists each read with reference, revision, coverage and label in its run report. I found no such list in the Rust harness's records; on the branch cfs rebuilds it in Python (`harness_control.py`, `record_command_reply`) |
| 3 | **Stored state as rows** with history, bulk load and tested size | 7,400 lines of stores, and whole-file rewrites of 29 MB | Built; needs a load test at 260,000 ledger rows and 13 GB of run records, most of which should not move |
| 4 | **Run labels on Fabric writes, narrower labels for parts of a run, and an agent sink in a stock deployment** | Release, provisional labels, much of 6,000 lines of authority; allows writes during the run | AGENT-29: an event has no place for the label. No production caller of `register_harness` |
| 5 | **Grants from a want's words** (`WantDelegation`, `IntentOnce`) checked at the sink, with `reach` | The rest of the authority code | Draft in specs#84, not merged |
| 6 | **Scheduled wake** for one row and handler | Much of 3,900 lines of waits, window edges, the day start | Plan form and parking table exist; no syntax, no writer, no firing |
| 7 | **A search view over everything the person may read, and standing queries** | Neighbor index (1,300 lines), much of the revisit clock (23% of the week's cost) | See report [08](08-search.md) |
| 8 | **Spending: one budget per person with priorities across rules**, held requests visible | 1,000 lines, and the all-or-nothing daily limit | Per rule and call site only |
| 9 | **Query programs as a tool**: a model writes one read-only program over views, and gets the result | A part of the 6 turns and 448,000 tokens per brief; reads of own data are about three quarters of calls | Not present; see report [03](03-harness-tools-cfc.md), section 4 |
| 10 | **Replay**: a space copy at a past point, a set clock, recorded model answers, paired comparison | 6,900 lines, and the main risk of the move | A clone procedure exists for pattern updates. I did not check clock or recorded answers |

Items 1, 2 and 6 together address "too blindly reactive". The same three serve
the claims pipeline.

## 10. Not checked

- Typed asks on live data. The stage table is from code and documents.
- Whether self-checks without a card wrote claims.
- The cause of the provider refusals.
- Whether the runtime can hold this data at size, and what it costs in memory.
- `wants-superclass/` and `work-generation/` were not read in full;
  `claims-and-facets.md`, `artifacts.md` and `status.md` were read by section.
- Other instances. All measurements are from one production instance, whose use
  may be unusual.
- The worked cases of CFC §13.14 (draft branch).
