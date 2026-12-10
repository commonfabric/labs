---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Ledger of the findings two review agents posted on the compiled row runtime specification (pull request #10481) on 2026-12-10, each with what the specification changed in answer; evidence the specification's failure tables cite."
---

# Ledger D: findings from two reviews of the compiled row runtime specification

Subject: pull request #10481, the specification under
`docs/specs/compiled-row-runtime/` and the plan under
`docs/plans/compiled-row-runtime/`, as they stood at commit `c12d4a7e05`.

This ledger continues the numbering scheme of
[the lessons record](../2026-12-09-compiled-relational-runtime-prototype/lessons.md)
and its ledgers A, B, and C. Those record a prototype. This one records
review findings on the specification written after it.

Sources, both read in full:

- [Review 6279704602](https://github.com/commonfabric/labs/pull/10481#pullrequestreview-6279704602), fifteen inline comments, entries D-001 to D-015.
- [Review 6279763838](https://github.com/commonfabric/labs/pull/10481#pullrequestreview-6279763838), fifteen inline comments, entries D-016 to D-030.

Both were written by review agents and posted from the repository owner's
account. Each entry gives the comment's identifier, where it points, the
finding in this ledger's words, and what the specification or the plan said
in answer when this record was made. Two entries, D-006 and D-020, concern a
mechanism that an owner's ruling of the same day removed.

### D-001 A restored space reopens with the grants and consumed claims of its backup
- Source: review 6279704602, comment 4872225392.
- Where: Server host, SERVER-47.
- Finding: A backup taken before a revocation holds the old grant. Raising the
  generation ends old sessions and cursors, and a new session is then evaluated
  against the old grant. Consumed claims and approvals are rewound the same way.
- Answer: The directory keeps an append-only journal per space of grants,
  revocations, access-control changes, and consumed claims, written after the
  space's own sync and before the acknowledgment. A restored space stays closed
  to reads and events until the journal has been applied (SERVER-47 to
  SERVER-49, T-SERVER-14).

### D-002 A position reused after a crash satisfies another space's dependency check
- Source: review 6279704602, comment 4872225417.
- Where: Across spaces and servers, the two commits of a rule across spaces.
- Finding: With overlapped commits, B can sync a result of A's batch at position
  p, A can crash before its own sync, and A can then commit other work at p. B
  keeps a result derived from a batch that never committed.
- Answer: The overlap is removed. The two commits are sequential: A's batch is
  durable before B reads it, nothing of a batch is released before it is
  durable, and no dependency record exists (XSPACE-12 to XSPACE-15,
  T-XSPACE-13).

### D-003 A dependent edit lands on another row when the server allocates differently
- Source: review 6279704602, comment 4872225430.
- Where: Client and rendering, CLIENT-46.
- Finding: A handler creates A under a condition and always creates B. The
  client predicts only B and queues an edit of its first allocation. Another
  commit makes the condition true, the outcome lists [A, B] by position, and the
  edit is applied to A.
- Answer: An outcome lists each minted identifier with its allocation site and
  ordinal at that site, the client matches by that cause, and a later event that
  names a predicted allocation the outcome does not hold is refused (CLIENT-46,
  T-CLIENT-5).

### D-004 A restore rewinds the allocator and an identifier is minted twice
- Source: review 6279704602, comment 4872225435.
- Where: Store and commit, the reservation of ingress numbers.
- Finding: The reserved bound of ingress numbers is in the same file as the
  rows. Restoring a backup rewinds it, and an allocation at the same site with
  the same ingress number and ordinal mints an identifier that an existing
  reference elsewhere already names.
- Answer: The reserved bound is also written to the directory's journal before a
  block is used, and a restored space resumes above the journal's bound
  (SERVER-48, STORE-70, T-SERVER-14).

### D-005 An event accepted on evidence cannot be replayed
- Source: review 6279704602, comment 4872225445.
- Where: Store and commit, the event record.
- Finding: The event record holds arguments and outcome and omits the evidence
  the event was accepted on, and the time it was admitted. Forward replay of an
  approval bound to a content digest fails its check.
- Answer: The event record holds the evidence and the admission time, and replay
  uses them (STORE-77, T-STORE-22).

### D-006 A link from a third space appears between the report and the routing switch
- Source: review 6279704602, comment 4872225451.
- Where: Lifecycle and migration, the linked group of spaces.
- Finding: The crossing-link report is checked before a group of spaces moves,
  and admission is frozen only for the members found. A space outside the group
  can gain a reference into it before routing switches.
- Answer: The mechanism no longer exists. The owner ruled that the whole
  deployment moves once, with every space closed for the move (LIFE-26,
  LIFE-36), so there is no group, no engine mark per space, and no link that
  crosses two runtimes.

### D-007 A sorted window breaks ties by row identifier where JavaScript keeps input order
- Source: review 6279704602, comment 4872225456.
- Where: Queries, views, and rules, VIEW-2.
- Finding: toSorted(compare).slice(0, 1) over a collection in the order [2, 1]
  with equal scores gives row 2 in JavaScript and row 1 under a tie-break by row
  identifier. Taking a window before a join has the same gap, because the join's
  output identity is a pair.
- Answer: An ordered output's total order is the stated keys, then the order the
  input had, then the row identifier. Windows, cursors, and indexes carry the
  whole key, and the window-before-join rewrite requires it below the join
  (VIEW-2, T-VIEW-21).

### D-008 A one-shot read is said to write nothing, and a skip read owes an audit record
- Source: review 6279704602, comment 4872225464.
- Where: Queries, views, and rules, VIEW-10.
- Finding: VIEW-10 says a one-shot query writes nothing durable. A one-shot skip
  aggregate must write a durable audit record with the read.
- Answer: A skip read that drops a contributor queues its audit record on the
  space's queue and returns only after the record is durable. It is measured
  against the durable-event target (VIEW-10, T-VIEW-22).

### D-009 A shared effect request is canceled while another consumer still needs it
- Source: review 6279704602, comment 4872225477.
- Where: Effects and agents, EFFECT-25.
- Finding: Two rows at one call site demand the same digest and share a pending
  response. One row changes its input, the request is canceled, and the other
  row is left without it. The pending row also blocks a new request.
- Answer: Demand is counted per response key, a request is canceled when its
  last consumer leaves, and a cancellation clears the pending row so the same
  key can be requested again (EFFECT-25, T-EFFECT-5).

### D-010 Batch equivalence is undefined for a latest-state rule that counts
- Source: review 6279704602, comment 4872225489.
- Where: Verification, a batch equals its events.
- Finding: A latest-state rule fires once for two matching writes in one batch
  and twice when the writes commit separately. A handler that increments gives
  different totals, and both runs obey the specification.
- Answer: The compiler refuses a latest-state handler that reads a field it
  writes or creates a row on each firing, and the test compares handler writes,
  occurrence-rule firings, and the state after latest-state rules have run
  (VIEW-64, T-VIEW-23).

### D-011 Two string constants get the same canonical bytes
- Source: review 6279704602, comment 4872225499.
- Where: Compiler and plan, PLAN-55.
- Finding: The language permits an unpaired surrogate. A UTF-8 encoder replaces
  it, so U+D800 and U+FFFD give the same bytes, and two different plans get one
  hash.
- Answer: Strings in a plan use the stored encoding of CORE-80, which keeps an
  unpaired surrogate, and vectors cover the two constants in the compiler and
  both builds (PLAN-55, T-PLAN-23).

### D-012 No measurement isolates what indexed storage contributes
- Source: review 6279704602, comment 4872225504.
- Where: Targets and measurement, the gate.
- Finding: The gate says that if indexed rows explain most of the gain, that
  part is carried forward alone. No milestone varies storage with the rest
  fixed, and no work package is assigned.
- Answer: A matched comparison runs each workload with indexed tables and with
  one encoded document per entity, with events, endpoint, authorization, and
  durability the same. M6.6 runs it, and Gate A's record requires both figures
  (TGT-41, T-TGT-13).

### D-013 The server's burst target is timed through browser rendering
- Source: review 6279704602, comment 4872225526.
- Where: The plan, M3.8.
- Finding: The 25 ms target for 100 concurrent events is defined in one process
  with no client. M3.8 ends its clock when the last browser shows the winner, so
  transport or drawing can fail a server that meets its target.
- Answer: M3.8 takes two measurements: the server row to the last durable
  outcome, and a browser row with a control that ends at the same place.

### D-014 The slice's workload tests compare an evaluator with itself
- Source: review 6279704602, comment 4872225534.
- Where: The plan, M3.3.
- Finding: M3.3 is done when the recomputation tests pass with the recomputing
  evaluator on both sides, so a wrong tally or order passes.
- Answer: The expected side is the reference interpreter over the rows each
  viewer may read, and a copy with a wrong count and one with the other tied
  winner must fail.

### D-015 The convergence floor sums three renders that run at once
- Source: review 6279704602, comment 4872225550.
- Where: The plan, M0.7.
- Finding: The floor of the convergence target adds one browser's render three
  times. Three browsers draw at the same time, so the sum overstates elapsed
  time and can force a feasible target to be revised.
- Answer: The floor uses one fan-out timed to the last of three browsers'
  completion, and the summed work is reported beside it.

### D-016 A binding between two patterns is matched by field identifiers no one shares
- Source: review 6279763838, comment 4872272513.
- Where: Data model, DATA-6 and DATA-34.
- Finding: Field identifiers are assigned by each pattern's own lock. Two
  patterns written apart can only agree on identifiers through a registry shared
  by every author, which the design does not have and should not need.
- Answer: Inside one lineage a field is matched by identifier. When a binding is
  made across lineages, fields are matched by exported name or recorded former
  name, type, optionality, and row mode, and the binding stores the map of
  identifiers (DATA-6, DATA-34, XSPACE-38, T-DATA-9).

### D-017 Branch-label narrowing leaks through early exits, in-place mutation, and fuel
- Source: review 6279763838, comment 4872272544.
- Where: Compiler and plan, PLAN-40.
- Finding: A narrowing accepted on a list of assigned values misses an arm that
  returns or faults, a local array or map changed in place, and a difference in
  fuel between arms. It also makes the executor's branch label differ from the
  reference interpreter's.
- Answer: The design has no narrowing. The branch label never shrinks in the
  reference interpreter, the executor, or the static flow check, and a narrowing
  rule is listed as a ruling the specification would have to give (PLAN-40,
  CORE-48, LABEL-31).

### D-018 Per-user writes of confidential values, and a floor confused with a ceiling
- Source: review 6279763838, comment 4872272558.
- Where: Labels and policy, LABEL-75.
- Finding: A bookmark or a draft on a confidential row writes a value into a
  user-scope field whose label is not comparable with the value's. Refusing it
  refuses ordinary features. Separately, a field's declared floor and its write
  ceiling were treated as one label.
- Answer: The write is a row of Rulings needed, with the proposal to store under
  the join. The static analysis keeps a declared floor and a write ceiling apart
  (PLAN-87). A public sequence cannot be advanced by a handler that read a
  confidential row (STORE-29).

### D-019 An integrity floor is checked once for a write site
- Source: review 6279763838, comment 4872272565.
- Where: Labels and policy, LABEL-22.
- Finding: Stored integrity is derived from the values read, so two rows written
  at one site can have different integrity. Checking the floor against the
  site's class passes a row from an unverified source. Evidence bound to a value
  also needs exchange rules to run at the commit check.
- Answer: The floor is checked for each distinct pair of produced record and
  requirement, and memoized (LABEL-22, T-LABEL-9). Which exchange rules run for
  value-bound evidence is a row of Rulings needed.

### D-020 Links through Home and profiles make every space one group
- Source: review 6279763838, comment 4872272574.
- Where: Lifecycle and migration, the linked group of spaces.
- Finding: Nearly every space links to a Home or a profile, so the rule that
  linked spaces move together freezes the whole deployment.
- Answer: The owner ruled that the whole deployment moves once, so the design
  says so and has no groups (LIFE-26).

### D-021 Overlapped commits across spaces expose state that is not durable
- Source: review 6279763838, comment 4872272581.
- Where: Across spaces and servers, XSPACE-12 to XSPACE-15.
- Finding: Running B's batch while A's sync is in flight lets readers of the
  file and the next batch see state that can roll back, breaks the rule that
  consumed claims survive recovery, and can drop a firing on a crash of one
  side.
- Answer: The two commits are sequential, as in D-002.

### D-022 Five gaps in how windows, rankings, partials, and lookups scale
- Source: review 6279763838, comment 4872272594.
- Where: Queries, views, and rules, VIEW-14 and VIEW-30.
- Finding: An index led by confidentiality alone walks rows whose existence or
  link is withheld. A ranking over groups of mixed classes reads every group. A
  partial keeps one integrity that a removal cannot restore. The change index
  lacks the partition. A lookup inside a filter invalidates by scan.
- Answer: Each index is led by a visibility class, and a window merges only the
  classes that hold rows (STORE-73, VIEW-14). Monotone aggregates stop early
  (VIEW-30). Partials are keyed by integrity too. The change index has the
  partition. A lookup is lowered to a join edge (VIEW-5). Tests: T-STORE-24,
  T-VIEW-23.

### D-023 Evidence of a gesture on one list item authorizes the action on another
- Source: review 6279763838, comment 4872272617.
- Where: Client and rendering, CLIENT-65.
- Finding: Evidence covers the plan, the template, and the action node, which
  every item of a list shares. Two items that show the same values are not told
  apart, and the row comes from the event.
- Answer: The nonce's record on the server holds the instance and the owning
  row, the signature covers the session's handles for both, and the server takes
  the row from the nonce's record only (CLIENT-65, CLIENT-80, T-CLIENT-20).

### D-024 The kept UI package imports the packages being replaced
- Source: review 6279763838, comment 4872272628.
- Where: The overview, what is replaced and what is kept.
- Finding: Most source files of the UI package import the client, the runner, or
  the renderer, so a kept component brings them to the new client. The shell is
  not listed. Text fields submit during composition, keep stale text after a
  reset, and send two events for one tap.
- Answer: The overview lists the shell, its library, and navigation. A work
  package moves the UI package and the shell's views onto an interface of
  handles and services before any component is bound (M8.8). The client's
  JavaScript has a byte ceiling, and a text field's binding has three stated
  requirements (CLIENT-11, CLIENT-12, T-CLIENT-20).

### D-025 A restore loses effect attempts, and demand never fires a rule
- Source: review 6279763838, comment 4872272651.
- Where: Effects and agents, EFFECT-12; queries, views, and rules, VIEW-63.
- Finding: Attempt reservations are in the space's file, so a restore forgets
  that a request was sent. A rule fires only on written rows, so a rule gated on
  demand or on a time bucket never fires.
- Answer: Attempt reservations and egress records are in the directory's journal
  (EFFECT-12, SERVER-48). A rule's trigger has three sources: written rows, the
  first consumer of a demand-gated trigger, and the clock passing a boundary
  (VIEW-63).

### D-026 Five contradictions between modules
- Source: review 6279763838, comment 4872272670.
- Where: Pattern language and five other modules.
- Finding: Recursion excluded in one module and permitted in another. Sites
  identified by ordinal in one and by a permanent name in another. Derived
  identity that changes with contributors. Plain evaluation that skips where the
  default refuses, and compares strings by code unit. A statement's partition, a
  missing issuer column, and template fields the client module promises and the
  plan lacks.
- Answer: Recursion that ends is permitted everywhere, and a call into a cycle
  is checked against the callee's declarations, so no fixed point is needed
  (PLAN-44). A site's identifier comes from the lock (PLAN-12). Derived identity
  is stated per operator (DATA-41). The harness models strict refusal and the
  string order (LANG-2). A statement's partition follows its existence label,
  the row has an issuer column, and a template's event bindings list lookups,
  session reads, and predictability, which the verifier checks (CORE-101).

### D-027 Row storage and the cost of waking a parked space
- Source: review 6279763838, comment 4872272684.
- Where: Store and commit, the row layout.
- Finding: Large values in the row make every read of the row pay for them,
  prior values are kept whole, the file is never vacuumed, and a park that
  truncates the log costs two syncs on the next wake. The reference hardware's
  wording calls a durable laptop run not durable.
- Answer: Large values are in a blobs table (STORE-76), prior values are kept
  per changed field, the file is vacuumed incrementally, and a park restarts the
  log without truncating it. A run whose sync reaches stable media on other
  hardware is reported as durable on other hardware.

### D-028 A row has no type for a principal
- Source: review 6279763838, comment 4872272705.
- Where: Pattern language, LANG-9.
- Finding: A member is stored as the text of an identifier or a copy of a name.
  A serializer turns a principal or a reference into text. A pattern that only
  passes a value on must still be able to read it.
- Answer: Principal is a field type that supports equality and lookup only
  (LANG-81), JSON.stringify refuses a value holding a principal or a reference,
  references carry a link label (STORE-75), and a pass-without-read wrapper is
  an open question (T-LANG-17).

### D-029 Controls in a ranked list, a first screen for a running client, and HTTP against the socket
- Source: review 6279763838, comment 4872272727.
- Where: Pattern language, the bakery example; client and rendering, CLIENT-59.
- Finding: The example's vote controls sit in a list sorted by votes, so a card
  moves when a vote lands. Every subscription carries a filled change list that
  a running client does not need. The first screen over HTTP is not bound to the
  session's sequence.
- Answer: The example keeps a ranked summary apart from cards in collection
  order. A subscription says whether it needs the filled change list. The HTTP
  response names its session, generation, positions, and place in the sequence
  (CLIENT-59, CLIENT-79, T-CLIENT-20).

### D-030 Gaps in the plan: where rewrites live, missing dependencies, unassigned tests, the size ceiling
- Source: review 6279763838, comment 4872272738.
- Where: The plan, M11 and others.
- Finding: Rewrites beside originals fail today's pattern check. No skill
  describes a rewrite. M11 needs M9. M1's packages are said to run at once and
  do not. M9.5 and M8 own the same files. Several tests are assigned to no
  package. The WebAssembly ceiling is recorded after the fact. The unsafe-code
  lint as worded cannot be applied.
- Answer: M11.6 gives rewrites a root and a skill. M11.7 needs M9. M1's order is
  corrected. M9.5 owns its own directory. The execution guide assigns every test
  no package names, and the catalog's script checks it. The ceiling is set in
  M0.4 before M1 (CORE-17). CORE-2 names the lints that can be applied.
