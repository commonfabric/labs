---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Published work on incremental views, claims and code as tool calls, read on 2026-12-22."
---

# Public prior art: broad reactivity, claims, and code as tool calls

Web sources read 2026-12-22. An arXiv link carries the month of the first
version. "Docs" means a living page with no fixed date. Sections titled "What
the sources show" report sources. Sections titled "What transfers" are my
inference. Statements about this runtime come from the reports on the [engine
and server](01-engine-and-server.md) and on [search](08-search.md), or from the
cited spec clause; I did not check which of those clauses are built. I ran
nothing and reproduced no paper's result.

## Conclusion

1. **Do not import an incremental dataflow engine.** Its joins need state as
   large as their inputs. The runtime already chose the cheaper form for many
   small spaces: joins probe the store's own indexes (VIEW-56). What is missing
   is the control around expensive steps.
2. **The missing primitive is a rule with a cursor, a batch and a freshness
   target.** Mature systems mark data stale cheaply at write time and do the
   work later, under a stated lag, a "since last handled" cursor and a guard
   against overlapping runs. The [engine report](01-engine-and-server.md) found
   that `once` evaluates its whole query on every event.
3. **Store every model decision as a row, including the negative ones.** Key it
   by model, question and a digest of the input. Decide per collection whether
   to refresh on write or on read, by comparing how often it is read with how
   often its input changes.
4. **Matching new items against many standing questions is solved in outline.**
   Index the questions, shortlist by term and embedding, then decide with a
   small model. Recall is limited by the first stage, and thresholds have to be
   calibrated per question.
5. **A claim needs its exact support, more than one possible support, and a
   validity state.** Withdraw it when it is read, by walking its support, with
   no model call. Support recorded only as "the rows I cited" misses records
   that arrive later, so a claim also needs the query it depended on.
6. **Never define a person as a connected component of match edges.** One wrong
   edge can destroy the result. Use verified merges, stored non-matches, and ids
   that survive merges and splits.
7. **Code tool calls help for chains and fan-out, not for single calls.**
   Leaving return types out of the stubs lowered success by up to 40 points.
   Fewer tokens did not reliably mean lower cost.
8. **Use a checked subset of TypeScript, with handles as operands of a small
   total language.** I found no evidence for new syntax and some against it.
   Program structure stops the known static attacks, at a real cost in completed
   tasks.

## A. Work that reacts to broad inputs

### What the sources show: incremental view maintenance

| System | Joins and aggregates | Top-k, min, max | Recursion | State and batching |
| --- | --- | --- | --- | --- |
| [DBSP](https://arxiv.org/abs/2203.16684) (2022-03) | Work proportional to the change. Join and distinct keep state proportional to the relations | Not efficiently incremental in general | Same number of iterations as a full run in the worst case | State also grows with changes across iterations |
| [Feldera](https://www.feldera.com/blog/feldera-storage) (blog); [transactions](https://docs.feldera.com/pipelines/transactions/) (docs) | As DBSP. "Fundamentally a time-space tradeoff" | As DBSP | As DBSP | Spilling to disk saves 25–75% of memory on heavy queries and is up to 2–3 times slower. A backfill runs as one transaction, because computing every intermediate update can cost more |
| Materialize: [arrangements](https://materialize.com/docs/markdown-docs/fundamentals/concepts/arrangements/index.md), [optimization](https://materialize.com/docs/transform-data/optimization/), [recursion](https://materialize.com/docs/sql/select/recursive-ctes/) (docs) | Shared in-memory indexes | A hierarchy of partial results; size hints reduce its memory | Supported, with an explicit recursion limit because a query may not terminate | Restart rebuilds state and [memory peaks](https://materialize.com/docs/concepts/hydration/) |
| [Noria](https://www.usenix.org/system/files/osdi18-gjengset.pdf) (2018-10) | Partial state: evicts keys and recomputes them on demand | Same | Not checked | Eventual consistency only |
| [Turso](https://docs.turso.tech/sql-reference/statements/create-materialized-view.md) (docs) | DBSP in a SQLite-compatible engine, same transaction | Not checked | No view over a view | Experimental |
| [DDlog](https://github.com/vmware-archive/differential-datalog) | Incremental Datalog, in memory | Not checked | Yes | Archived 2026-07-13 |
| [Soufflé, incremental](https://comp.anu.edu.au/sapling/2019/abstracts/zhao-abstract.pdf) (2019) | Counts derivations | Not checked | Counts per iteration, which avoids deleting too much and deriving it again | Later work switches to a full run for large changes (search summary only) |

**Memory can fail first.** [Ammar et
al.](https://vldb.org/pvldb/vol15/p3186-ammar.pdf) (PVLDB, 2022) maintained
shortest-path queries over a changing graph. Ten queries took 0.2 s
incrementally and 6,100 s from scratch. At 20 queries the incremental version
ran out of its 10 GB. Dropping and recomputing some state allowed up to 20 times
more queries.

**Connected components** have a specialized algorithm with O(log² n) amortized
cost per insert or delete ([Holm et
al.](https://www.cs.princeton.edu/courses/archive/fall09/cos521/Handouts/polylogarithmic.pdf),
J. ACM 2001). It needs its own data structure and is not a relational view.

### What the sources show: demand, cutoff and freshness

| Idea | Source | What it does |
| --- | --- | --- |
| Early cutoff and minimality | [Build Systems à la Carte](https://www.microsoft.com/en-us/research/uploads/prod/2018/03/build-systems-a-la-carte.pdf) (2018) | An unchanged result stops its dependents. What to rebuild and in which order are separate choices |
| Cheap write, checking on demand | [Salsa in rust-analyzer](https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html) (2023-07) | A write only increases a version. Inputs carry a durability class, so a change to a volatile input skips checking everything built from durable ones. This removed about 300 ms per edit |
| Only observed results are computed | [Adapton](https://www.cs.umd.edu/~mwh/papers/hammer13adapton.html) (2014), [Incremental](https://blog.janestreet.com/introducing-incremental/) (blog) | Many writes are followed by one propagation |
| Target lag | [Snowflake](https://docs.snowflake.com/en/user-guide/dynamic-tables-target-lag) (docs) | "A staleness target, not a refresh interval". `DOWNSTREAM` refreshes only when a consumer needs it. An unchanged upstream skips the refresh |
| Switching to a rebuild | [Snowflake refresh modes](https://docs.snowflake.com/en/user-guide/dynamic-tables-refresh) (docs) | Rebuilds when incremental work would cost much more. It typically does not when the definition calls a model or external function, since repeating those calls costs too much |
| Composable conditions | [Dagster](https://docs.dagster.io/guides/automate/declarative-automation/automation-condition-reference) (docs) | `newly_updated`, `missing`, `in_progress`, `since_last_handled`. The [eager policy](https://docs.dagster.io/guides/automate/declarative-automation/customizing-automation-conditions/customizing-eager-condition) handles only the latest partition by default, which separates live work from backfill |
| Minimum interval | [dbt](https://docs.getdbt.com/docs/deploy/state-aware-about) (docs) | Also a choice of rebuilding when any or all inputs changed |

**Model calls inside a view** have two direct precedents, both new:

- [SemMV](https://arxiv.org/abs/2612.05260) (2026-12) keeps the accepted and the
  rejected rows of a model-evaluated filter. A refresh calls the model only for
  changed rows, and only if a field the filter reads changed. It refreshes early
  when reuse frequency times saving exceeds write frequency times refresh cost.
  It used 57% fewer calls than re-execution, with quality within 1%. Refreshing
  on every write made calls whose results nobody read; refreshing only on read
  delayed 21 of 32 queries in one trace.
- [DecideSQL](https://arxiv.org/abs/2612.00962) (2026-12) stores each decision
  under the decider, the question and a hash of the text. It reports how many
  decisions a query needs before calling a model.

**Expected value of information** is used in narrower settings. DecideSQL picks
the label that would most reduce the expected error of an answer. [Whang et
al.](https://mail.vldb.org/pvldb/volumes/6/paper/Question%20Selection%20for%20Crowd%20Entity%20Resolution)
(PVLDB, 2013; abstract only) pick the question with the highest expected gain in
entity resolution. A [survey](https://arxiv.org/abs/1905.06397) (2019-05) covers
resolution under a comparison budget. I found no system that uses this to
schedule recurring model work across a whole store.

### What the sources show: many standing queries, and when to act

- **Inverted matching.** Elasticsearch's
  [percolator](https://www.elastic.co/guide/en/elasticsearch/reference/8.19/query-dsl-percolate-query.html)
  (docs, 8.19) extracts terms from stored queries and indexes them. A new
  document selects candidates by term, and each candidate is verified. Queries
  whose terms cannot be extracted are marked and always evaluated.
- **Rule engines moved from eager to lazy.** Rete computes partial matches for
  all rules on each insert. Its successor in
  [Drools](https://docs.drools.org/8.44.0.Final/drools-docs/drools/rule-engine/index.html)
  (docs, 8.44) delays matching, propagates facts in batches, and is described as
  goal oriented.
- **Standing questions in natural language.** [Continuous
  Prompts](https://arxiv.org/abs/2512.03389) (2025-12, revised 2026-11) binds
  one question template to each row of a reference table and matches incoming
  items against the instances. An embedding shortlist before a model is 1.5–3.4
  times faster than the model alone and loses at most 0.03 in F1 or recall. The
  authors conclude that similarity can shortlist but not decide.
- **Cascades save money only when calibrated.**
  [FrugalGPT](https://arxiv.org/abs/2305.05176) (2023-05) reports up to 98%
  lower cost. [LOTUS](https://arxiv.org/abs/2407.11418) (2024-07) reports up to
  1,000 times faster semantic operators with accuracy bounds.
  [Palimpzest](https://arxiv.org/abs/2405.14696) (2024-05) and
  [DocETL](https://arxiv.org/abs/2410.12189) (2024-10) optimize pipelines. A
  [2026-11 study](https://arxiv.org/abs/2611.23898) finds that thresholds do not
  carry over between queries and that calibration can cost more than it saves.
- **Small decision models need prepared state.** One-pass decision models were
  [errorless on single-record lookups](https://arxiv.org/abs/2610.24929)
  (2026-10) and fell to 53–80% when the answer depended on up to sixteen
  updates. Their confidence did not reveal a stale input.
- **Agents act too often.** In [ProEvent](https://arxiv.org/abs/2607.17701)
  (2026-07), one model acted in 96.5% of the steps that needed no action and
  missed 21.9% of those that did. A [graph model with 1.16 million
  parameters](https://arxiv.org/abs/2605.30152) (2026-05) over events and
  entities decided when to act in 11 ms. It cost at most a quarter of a
  language-model trigger and raised F1 by 16.7 points on average over 14 agents.

### What transfers

| Extension | From | How it fits here |
| --- | --- | --- |
| Rule over rows changed since a cursor, with maximum batch and minimum interval | Dagster, dbt, Feldera transactions | The [engine report](01-engine-and-server.md) proposes `onChanged`. It must not reuse latest-state mode unchanged: VIEW-64 has the compiler refuse a latest-state handler that creates a row on each firing, and a claims step does exactly that. Committing the cursor with the writes gives each change one effect |
| Freshness as a target | Snowflake | EFFECT-27 already matches `DOWNSTREAM`: a request repeats only while its value has a consumer. The missing half is a target for work with no viewer |
| Overlap and readiness guards | Dagster | Hold a firing while a run for the same key is in progress or an input is missing |
| Separate lanes for live changes and backfill | Dagster, Feldera | A large import should not use the live budget. VIEW-69 keeps budgets per rule and label class, not per lane |
| Decision rows, including rejections | SemMV, DecideSQL | A request keyed by digest is the same mechanism. Two additions: compute the digest only from fields the question reads, and show the count of missing decisions before spending |
| Early cutoff after a model step | Build Systems, Salsa | Compare the normalized typed result with the stored one, and stop dependents if equal |
| Durability classes | Salsa | Record per input whether it is chat-like or profile-like, so frequent rows do not wake rules over slow ones |
| Index of standing questions | Percolator, Continuous Prompts | The [search report](08-search.md) reaches the same design with ordinary search in the reverse direction. Count and show the questions that cannot be indexed |
| Two metrics | SemMV, ProEvent | Model results never read; actions taken when none was needed |

Module 07 already specifies a recursive walk as "recompute for the roots a
change can reach". That suits graph-shaped work if the reach is bounded.

### What does not transfer, and why

- **In-memory dataflow state per space.** Tens of thousands of mostly parked
  spaces would each pay to rebuild it.
- **Eventual consistency (Noria).** Labels and plans are checked against a
  position in the store.
- **The assumption that operators are deterministic.** Batching several items
  into one prompt changed answers in Continuous Prompts, within 4% accuracy. The
  test "recompute equals incremental" holds only if the model's answer is stored
  as an input, as EFFECT-24 does.
- **A ready formula for the value of information.** Start with SemMV's rule,
  which needs only counts of reads, writes and cost.

## B. Systems that maintain claims

### What the sources show: retraction and contradiction

- **Truth maintenance.** A justification-based system marks a belief IN or OUT
  from recorded justifications. An assumption-based one stores every set of
  assumptions that supports a belief, and the number of contexts can be
  exponential. Formal belief revision is co-NP-complete in general
  ([survey](https://arxiv.org/abs/2608.14567), 2026-08), and the survey finds
  little guidance on where its preference order comes from.
- **Provenance semirings** ([Green et
  al.](https://www.cs.ucdavis.edu/~green/papers/pods07.pdf), 2007) record
  alternatives as a sum and joint use as a product. A derived fact survives a
  deletion if one alternative remains.
- **Withdrawal at read time.** [Tether](https://arxiv.org/abs/2610.25123)
  (2026-10) records the exact versions each verdict came from. A read withdraws
  any verdict whose support failed anywhere, with no model call. It published
  0.3% of objects with a failed ancestor, against 62% for a memory of plain
  facts, with 37% fewer checks than checking everything. The failed share rose
  to 9–22% when relations arrived in different sessions.
- **Detection is worth only as much as repair.** In
  [MemShift](https://arxiv.org/abs/2611.02338) (2026-11), open models re-derived
  at most 25% of defined values correctly, against at least 91% for exact
  recomputation. Programs that the model wrote over typed records closed most of
  the gap. Keys built from cited records missed 16.9% of changed items after a
  source revision and 32.4% after a redefinition, mostly because records joined
  later.
- **Not every dependent needs repair.** [Chae et
  al.](https://arxiv.org/abs/2611.35443) (2026-11) show that recording a subset
  of parents sufficient to force the conclusion reaches 95–100% of stale state.
  [StateGraph](https://arxiv.org/abs/2611.02912) (2026-11, 50 authored cases)
  grades edges as strict or weak and invalidates only when a strict one fails
  and no independent support remains.
- **Order of repair.** [MemoRepair](https://arxiv.org/abs/2605.07242) (2026-05)
  withdraws all affected items first, then republishes validated ones. Exposure
  to invalid items fell from 70–94% to 0% when provenance was complete.
- **Contradictions.** [CLASH](https://arxiv.org/abs/2611.36774) (2026-11)
  retrieves candidate pairs with context, then verifies them in context: F1
  .84–.92, against at most .34 for inference models or whole-document prompts.
  [Pairwise checks](https://aclanthology.org/2026.emnlp-main.364.pdf) (EMNLP
  2026) miss sets that conflict only jointly. The proposed repair removes few
  claims from small conflicting subsets.

**Evidence against storing derived claims.**
[Chu](https://arxiv.org/abs/2610.03902) (2026-10) charged for ingest, revision
and every use. On short records every memory pipeline cost at least twice as
much as reading the sources again. At about 10,000 tokens memory became cheaper
than full re-reading after 2–14 uses, but reading only the relevant sources
stayed cheapest. The test used 7B models and no retrieval.

### What the sources show: knowledge bases and agent memory

| System | Update rule | Result, and who reports it |
| --- | --- | --- |
| [Knowledge Vault](https://www.cs.ubc.ca/~murphyk/Papers/kv-kdd14.pdf) (2014) | Fuses extractors; uses the square root of the source count so that repetition counts less | 1.6B triples, 271M at 0.9 or above; about 90% of the 0.9 group true (authors) |
| [NELL](https://www.cs.cmu.edu/~tom/pubs/NELL_aaai15.pdf) (2015) | Coupled constraints between learners | Over 80M weighted beliefs, "many incorrect" (authors) |
| [Wikidata](https://www.wikidata.org/wiki/Help:Ranking) (docs) | Conflicting values coexist, ranked preferred, normal or deprecated, with a reason. Wrong claims are deprecated, not deleted | In production use; no evaluation sought |
| [DeepDive](https://arxiv.org/abs/1502.00731) (2015-02) | Incremental grounding and inference | Up to 360 times faster grounding (authors) |
| [Zep/Graphiti](https://arxiv.org/abs/2501.13956) (2025-01) | Two time axes: when true, and when recorded. A model compares a new fact with similar ones, and the newer wins | Up to 18.5% better on LongMemEval (vendor) |
| Mem0: [paper](https://arxiv.org/abs/2504.19413) (2025-04), [report](https://mem0.ai/blog/state-of-ai-agent-memory-2026) (2026) | First add, update, delete or ignore. **Since April 2026 extraction only adds**, and retrieval resolves | LoCoMo 92.5 (vendor). The report calls stale but relevant memories an open problem |
| [A-MEM](https://arxiv.org/abs/2502.12110) (2025-02), [HippoRAG 2](https://arxiv.org/abs/2502.14802) (2025-02) | Linked notes that rewrite older notes; graph retrieval | Better than their baselines (authors; abstracts only) |

Memory scores deserve little weight. A [survey of 52
systems](https://arxiv.org/abs/2608.15008) (2026-08) found that only 21% report
any efficiency figure and that no design wins overall. One LoCoMo run took 7,624
model calls and 23 hours with Zep, 8,984 calls with Mem0, and about ten minutes
with plain text search.

### What the sources show: entity resolution

- **Later records must be able to undo earlier links.** [Gruenheid et
  al.](http://www.vldb.org/pvldb/vol7/p697-gruenheid.pdf) (PVLDB, 2014) allow
  merge, split and move among affected clusters. F-measure was about .9, against
  .82 for a method that only merges.
- **Connected components can fail completely.** In a [2026-07
  study](https://arxiv.org/abs/2607.26298) F1 fell from .540 to .000 on one
  dataset and from .667 to .002 on another where the matcher was imprecise.
  Sparse records acted as bridges. "Verified merge" requires up to three
  representatives of each cluster to match, and any veto blocks it. A [2026-09
  study](https://arxiv.org/abs/2610.00566) reports up to 66% less error with
  community detection than with transitive closure, and more false merges as the
  population grows.
- **Compare with entities, not records.**
  [Senzing](https://senzing.com/entity-centric-learning/) (2024-05) says it
  compares a new record with whole entities, corrects earlier decisions, and
  gives the [same result in any arrival
  order](https://senzing.com/entity-resolution-insights-and-implications-for-ai-applications/)
  (2023-08). These are vendor claims, and I found no independent test.
- **Cheap passes first.** Graphiti replaced model-only matching with exact, then
  hashed similarity (accept above 0.9), then the model for the rest ([Zep
  blog](https://blog.getzep.com/graphiti-hits-20k-stars-mcp-server-1-0/)). Short
  names skip the similarity step. Its [help
  page](https://help.getzep.com/how-graph-creation-works) prefers two nodes over
  one wrong merge, because a wrong merge is hard to undo.
- **Stable ids.**
  [Zingg](https://www.zingg.ai/post/the-zingg-id-a-persistent-load-bearing-identifier-for-your-entity-graph)
  keeps one id by a fixed rule and redirects the other. After a split the
  original cluster keeps the id. Wikidata
  [redirects](https://www.wikidata.org/wiki/Help:Redirects) merged items.
- **Diagnostics.**
  [Splink](https://moj-analytical-services.github.io/splink/topic_guides/evaluation/clusters/graph_metrics.html)
  (docs) reports bridge edges and cluster density.

### What transfers

1. **Append-only claims, with resolution as a view.** Wikidata works this way
   and Mem0 moved toward it. A claim row carries subject, property, typed value,
   the source's time, the record's time, source, extractor and version, and
   confidence. Rank and reason are separate rows, so that a person's decision
   outlasts a new extraction.
2. **Support as rows**, naming exact versions and grouped into alternatives. A
   claim stays active while one group is intact.
3. **Four states**, as in [PACMI](https://arxiv.org/abs/2610.05732) (2026-10):
   active, needs checking, historical, superseded. Mark needs-checking at write
   or read by a bounded walk, with no model call. Repair later under the budget
   of section A.
4. **Predicate dependencies.** Store the query and position a claim was derived
   from as well as the rows it cited. The runtime has the parts: VIEW-58
   compares a parked view's registered key ranges with the change index. This
   addresses the joined-later failure in MemShift.
5. **Definitions compile, extraction uses a model.** "Close contacts are people
   with whom…" should be a pattern over typed rows. The model extracts, judges
   and proposes definitions. It does not recompute them.
6. **Contradiction search in three steps**: same subject and property by index,
   then neighbors by embedding with context, then a check of small sets.
7. **Entities**: match edges and non-match edges as rows, a verified merge step,
   a size limit that sends a cluster to review, and a redirect row on merge. A
   person's non-match is a veto that no score overrides.
8. **Count sources once.** Forwarded mail, or the same text from two importers,
   is one source.
9. **Expand claims only when they will be read.** Chu's result suggests deriving
   on demand for rarely read subjects, and in advance only for those above a
   read threshold.

After a split, which part keeps the id depends on history, so ids cannot be
independent of arrival order. The grouping itself can be, and replaying the same
records shuffled tests it.

**An open question the literature does not cover.** A derived claim carries the
labels of all its support. If two alternative supports have different labels, a
reader may be cleared for only one of them. Resolution then has to run per label
class. This needs a CFC ruling before a claim schema is fixed.

### What does not transfer, and why

- **Full assumption sets and formal belief revision**, because of growth and
  because they need a preference order nobody can supply.
- **Global probabilistic inference** (DeepDive), because a small change can move
  many probabilities and none has a short explanation. Calibrated scores per
  source and property are enough to rank.
- **Newest wins** (Graphiti), because an importer can deliver old facts late.
  Compare the source's time, and let conflicts coexist.
- **A model call per new edge**, by cost.

## C. Code as tool calls, with values the model cannot read

### What the sources show: gains and failures

| Source | Gain | Failure or limit |
| --- | --- | --- |
| [CodeAct](https://arxiv.org/abs/2402.01030) (2024-02) | Up to 20% higher success than JSON or text, over 17 models | |
| [Bitter Lesson of Tool Calling](https://arxiv.org/abs/2608.06370) (2026-08) | Matches or beats JSON on 11 of 14 models; 18.8 points better on chains of 12 or more | No gain on short chains. Three older models lose 20–27 points |
| [Beyond Plain MCP](https://arxiv.org/abs/2611.19123) (2026-11, pre-registered) | 70–90% fewer tokens, higher utility | **Removing return shapes from stubs lost 22.7 and 39.5 points for two of three agents**. The third lost 1.7, not significant |
| [Six Pitfalls](https://arxiv.org/abs/2612.15434) (2026-12, pre-registered) | 17–22% cheaper per task for two of six models, on one of two suites | Ignoring cache prices reversed the sign for three of six models. One model cost 101% more per solved task |
| Anthropic: [tool use](https://www.anthropic.com/engineering/advanced-tool-use), [code with MCP](https://www.anthropic.com/engineering/code-execution-with-mcp) (2025-11, vendor) | 37% fewer tokens on complex tasks. Searching for tools cut context 85% and raised one model from 49% to 74%. One example fell from 150,000 to 2,000 | The [API docs](https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling) say the setting that limits callers is not a security boundary |
| Cloudflare: [Code Mode](https://blog.cloudflare.com/code-mode/) (2025-09), [for MCP](https://blog.cloudflare.com/code-mode-mcp/) (vendor) | Two tools, `search` and `execute`, at about 1,000 tokens instead of 1.17M for 2,500 endpoints. Credentials stay outside the sandbox | No success rates given |

### What the sources show: security through program structure

| System | Mechanism | Security and utility |
| --- | --- | --- |
| [CaMeL](https://arxiv.org/abs/2503.18813) (2025-03) | A planner that never sees untrusted data writes restricted Python. An interpreter tracks sources and readers of each value | 77% of AgentDojo tasks, against 84% undefended; about 2.8 times the tokens. Policies interrupt 34% of cases, or 53% when control dependence is tracked. Fails when the plan depends on data the planner cannot read |
| [FIDES](https://arxiv.org/abs/2505.23643) (2025-05) | Hides a value only when it would raise the context's label. A separate model answers typed questions about hidden values, and a boolean may be treated more leniently than a string | Stops all AgentDojo attacks. Loses up to 24.5% utility against no checks. Hiding every value is far worse |
| [RTBAS](https://arxiv.org/abs/2502.08966) (2025-02), [Progent](https://arxiv.org/abs/2504.11703) (2025-04) | Dependency screening; allow rules per call | RTBAS loses about 2% utility under attack |
| [LBAC](https://arxiv.org/abs/2605.12863) (2026-05) | The model writes typed Haskell; policies are types and labels | On AgentDojo's Slack suite, 8–10 of 21 tasks with policies against 14–18 without. About twice CaMeL with policies. 0.13 retries per call |
| [Tracked capabilities](https://arxiv.org/abs/2603.00991) (2026-03) | Scala with a `Classified` type that accepts only pure functions | Matches normal tool calls on τ²-bench; at most 8% of snippets needed a retry. On AgentDojo with o4-mini it completed less than CaMeL in all four suites |
| [LACUNA](https://arxiv.org/abs/2605.28617) (2026-05) | Whole program checked before any effect | The text says "on par", but its Table 2 shows 76.0% against 90.0% |
| [RefCompiler](https://arxiv.org/abs/2612.18054) (2026-12) | The model sees a handle and its column types, and writes expressions in a total language. Errors contain no cell values | 97.9% exact, 12 points above CodeAct. Compiles in 1–3 ms. No attack succeeded |
| [multi-CaMeL](https://arxiv.org/abs/2610.05640) (2026-10) | Separate instruction and data channels between agents | CaMeL's guarantee does not survive one agent calling another. 0.0% attack success, against 0.2% and 12.9%. On a separate utility benchmark CaMeL cost 21.6 points on average, 13.4 on the two strongest models |

[Narisetty et al.](https://arxiv.org/abs/2606.26479) (2026-06) warn that
defenses of this kind were tested only on fixed attacks. Their small adaptive
test of Progent did not break it. The LBAC authors report that current models
resisted all 105 AgentDojo attacks even with no policy, so that benchmark no
longer separates designs.

### What the sources show: language choice

- **Unfamiliar languages cost accuracy.** With a full specification of an unseen
  language, one frontier model solved [58%, against 88% in
  Python](https://arxiv.org/abs/2605.15607) (2026-05). It chose the same
  algorithms and could not express them. Across 18 domain languages, [31% of
  outputs parsed and 12% were correct](https://arxiv.org/abs/2611.05168)
  (2026-11), and the language explained far more of the variation than the
  model.
- **One counterexample.** A small, constrained pipeline language learned from
  the prompt reached [95.8%](https://arxiv.org/abs/2512.23214) (2025-12), and
  100% against 60% for Python on multi-step tasks. Its author wrote the
  benchmark.
- **Types help.** Restricting decoding to well-typed TypeScript [more than
  halved compile errors](https://arxiv.org/abs/2504.09246) (2025-04).
- **Gap.** I found no comparison of a new language with a subset of a familiar
  one on the same tasks.

### What transfers

1. **A one-shot mini-pattern**: a TypeScript expression compiled to a verified
   plan, checked completely before any effect. LBAC, Tracked capabilities and
   RefCompiler each do part of this. The runtime already has a verifier and
   labels.
2. **Handles as operands.** By TOOL-15, tools take a handle to read a row or
   call a verb. The next step is `filter`, `map`, `join`, `count` and record
   construction over handles, with only the type visible. The result is another
   handle, or a write to a sink whose label admits it.
3. **Errors without values.** Report source position, expected type and nearby
   names. An error that quotes a cell would release its value.
4. **Generated stubs with return types**, taken from each pattern's declared
   queries and verbs. Offer `search` for tools and load signatures on demand.
5. **A typed question about a hidden value.** The result is a boolean or
   enumeration with its own label. Whether low capacity permits a release is a
   CFC ruling. The FIDES authors warn that such policies endorse untrusted
   values and did not use them in their evaluation.
6. **Control dependence in labels.** Branching or looping on a hidden value has
   to raise the label of what follows. Without this, a program leaks through
   which calls it makes.
7. **Keep ordinary calls** for single actions, and use code for chains, fan-out
   and joins.
8. **Plan in steps.** Compile a fragment, run it, let the model see types and
   permitted results, then write the next. This avoids CaMeL's fixed plan, but
   each permitted result raises the label of the next step.
9. **Measure** billed cost per solved task, and completed tasks with policy on
   and off.

### What does not transfer, and why

- **A general Python or JavaScript sandbox.** It isolates the machine and does
  not track where a value goes.
- **A second interpreter with its own labels** (CaMeL). It would duplicate the
  kernel's decisions.
- **Hiding everything by default.** FIDES reports results up to 57.5% better
  than a planner that did so.
- **New syntax**, on the evidence above.
- **Published security rates as a guarantee.** They come from static benchmarks.
  The argument here has to rest on the kernel's checks.

## Not checked

- Read only as an abstract, search summary or vendor page: A-MEM, HippoRAG 2,
  Whang et al., Soufflé's later work, Senzing. Long papers were read in the
  parts that bear on the question, not cover to cover.
- Not found or not readable: Letta's results page; the full text of Fabret et
  al. (SIGMOD 2001) on publish/subscribe matching; a figure for smolagents'
  savings.
- Not researched: Dung-style argumentation, Dedupe as a separate tool, and state
  handling in RisingWave beyond its overview page.
- No cost of any proposal was measured on this runtime. The table entries under
  "What transfers" are design suggestions, not results.
