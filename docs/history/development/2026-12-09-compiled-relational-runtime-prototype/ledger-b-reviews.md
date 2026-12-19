---
status: historical
created: 2026-12-09
archived: 2026-12-09
reason: "Ledger of every review finding posted on the compiled relational runtime prototype (pull request #10472) as of 2026-12-09, and one comment posted on 2026-12-10; evidence for the lessons record beside it."
---

# Ledger B: review findings on commonfabric/labs#10472 ("compiled relational runtime")

Head commit reviewed last: `c42dbdfdc6`. Fetched 2026-12-09 (local) with `gh api --paginate` from
`pulls/10472/reviews` (7 reviews), `pulls/10472/comments` (101 inline comments, none of them
replies), and `issues/10472/comments` (6 issue comments). A seventh issue comment, 7577239924, was posted on
2026-12-10 and is entered at the end, as B-171 to B-174.

Part of [the lessons record](lessons.md). Not covered here: review 6272382330 and issue comments
7572264916 and 7572818682, which [ledger C](ledger-c-further-review.md) covers, and issue comment
7575960547, which states decisions and no findings. The one inline comment that GitHub attaches to review 6272382330 (id 4866328565) has its
own id and is included, in B-092 and B-115.

## Conventions used below

- `crt/` stands for `runtime/compiled-runtime/`. Other paths are from the repository root.
- Source names:
  - **Codex bot** = `chatgpt-codex-connector[bot]`, review 6267053475 on `b58c5b9993` (5 inline
    comments; the review body and the bot's summary comment 7562025415 carry no findings of their
    own, only the status "completed, findings unresolved").
  - **Cubic r1** = `cubic-dev-ai[bot]`, review 6267167619 on `b58c5b9993` (60 inline comments).
  - **Cubic r2** = `cubic-dev-ai[bot]`, review 6271693143 on `085bf95e96` (30 inline comments).
  - **Cubic r3** = `cubic-dev-ai[bot]`, review 6271746660 on `c42dbdfdc6` (2 inline comments).
  - **seefeldb R1** = review 6272360601 on `c42dbdfdc6` (cf-review via Codex, body only).
  - **seefeldb R2** = review 6272757808 on `c42dbdfdc6` (cf-review via Codex, body plus 3 inline
    comments).
  - **seefeldb I1** = issue comment 7575409019 ("Pattern composition and migration gaps").
  - **seefeldb I2** = issue comment 7575485356 ("What direct compilation tells us about the pattern
    language").
- URLs: an inline comment is `https://github.com/commonfabric/labs/pull/10472#discussion_r<id>`, a
  review is `...#pullrequestreview-<id>`, an issue comment is `...#issuecomment-<id>`.
- seefeldb R1 notes that `c42dbdfdc6` changed three documents only; the runtime, patterns, WASM,
  tests, and benchmarks are those of `085bf95e96`.
- Line numbers are those of the commit the reviewer read: `b58c5b9993` for Cubic r1 and the Codex
  bot, `085bf95e96` for Cubic r2, `c42dbdfdc6` for Cubic r3 and seefeldb.
- "Status" repeats Cubic's own mark ("Addressed in `<commit>`") or says the comment carries no such
  mark. I did not verify the marks. One spot check disagrees with a mark: see B-064.
- Cubic prefixes a finding with "cf-review" when its Common Fabric review agent produced it; that is
  noted as "(cf-review agent)".

---

## Pattern language and authoring surface

### B-001 Three numeric representations share the author-facing type `number`
- Source: seefeldb I2.
- Where: `crt/src/stdlib/pattern-dsl.ts:70-80`.
- Finding: The DSL exposes `i64`, `f64`, and `decimal128` to authors as `number`. An author cannot
  see which representation a value has, and a mixed operation has no defined conversion. B-030 is
  the miscompile this produced.
- Rule: Each numeric type in the pattern language has one representation. A mixed-type operation
  requires an explicit conversion. Overflow and division behavior are specified so that every
  backend gives the same result.
- Proposed fix: `number` for binary64, an explicitly bounded signed 64-bit integer type with bigint
  literals, and a decimal type with explicit rounding.

### B-002 An executable value can have no known layout
- Source: seefeldb I2.
- Where: `crt/src/compiler/lower.ts:243-316`.
- Finding: The lowerer can turn an unknown type into `utf8` and can unwrap an unchecked type
  assertion. Code whose types the compiler did not resolve is still compiled.
- Rule: Every executable value has a statically known layout. An unresolved type, `any`, or an
  unproved cast is a compile error reported at its source span. External JSON is decoded at the
  boundary.
- Proposed fix: Keep interfaces, object literals, discriminated unions, `satisfies`, and generics
  whose uses resolve to concrete types.

### B-003 Absent row, nullable field, and omitted patch field are not distinguished
- Source: seefeldb I2.
- Where: authoring language as a whole (no line given).
- Finding: The language does not separate an absent row from a nullable field from a field omitted
  from a patch, and the distinction is not preserved through outer joins. Tests for presence can
  therefore confuse a missing value with zero or the empty string.
- Rule: The three cases are distinct in the type system and stay distinct through outer joins.
  Inserts are checked as complete records and updates as typed patches. Presence is tested
  explicitly, so zero and the empty string remain valid values.
- Proposed fix: Narrow the result of `find` once and test presence explicitly.

### B-004 Collections and identities are passed as encoded strings
- Source: seefeldb I2.
- Where: `crt/patterns/lunch-poll.tsx:739-754`.
- Finding: Lunch Poll receives its vote keys as one newline-encoded string and splits it inside the
  handler. Collections and entity identities have no real types on the authoring surface.
- Rule: Collections and identities are typed. A handler iterates typed rows or opaque system-minted
  references with `for ... of`. A reference carries its target type and rights, and a display id
  resolves to a reference.
- Proposed fix: As in the rule.

### B-005 The executable call graph is not closed
- Source: seefeldb I2.
- Where: authoring language and `crt/src/compiler/lower.ts` (see B-033 for the name-based cases).
- Finding: Listed under "what I would tighten": the executable call graph is not closed,
  intrinsics are not resolved by symbol, and dynamic dispatch has no explicit form.
- Rule: The executable call graph is closed. It contains standard methods, imported pure functions,
  and immutable typed captures. Intrinsics resolve by symbol, not by name. Dynamic dispatch is an
  explicit tagged choice.
- Proposed fix: As in the rule. Effects through helpers are B-113.

### B-006 A hand-built composite key diverges from the canonical encoding
- Source: Cubic r1, inline 4861952189 (cf-review agent). Status: no "addressed" mark.
- Where: `crt/patterns/lunch-poll.tsx:336`.
- Finding: `castVote` builds its vote key with string concatenation, `'["' + callerDid + '","' +
  optionId + '"]'`. `voteKeyFor()` uses `JSON.stringify([profileDid, optionId])`. The two differ for
  values that contain quotes or backslashes, so a canonical key fails the handler's check.
- Rule: The language provides one canonical, compiler-supported encoder for composite keys, and
  authored code does not reproduce the format by hand.
- Proposed fix: Use a shared, compiler-supported canonical tuple-key encoder.

### B-007 A bounded key scan is treated as a complete scan
- Source: Cubic r2, inline 4865732823 (cf-review agent, P1), status: addressed in `5ad5615`; Cubic
  r2, inline 4865732901 (P2), status: addressed in `5ad5615`.
- Where: `crt/patterns/lunch-poll.tsx:868`; `crt/patterns/profile-home.tsx:842`.
- Finding: Handlers call `keys` with a fixed limit and report success after one batch. The
  benchmark seeds 10,000 votes, but `resetVotes` deletes at most 5,000. `replaceRefusedPrivateInbox`
  clears only the first 1,000 inbox rows. Cleanup and visit snapshots silently omit rows past the
  cap.
- Rule: An operation over "all matching rows" either processes all of them or fails. A limited
  scan returns a visible continuation, and the language makes ignoring it an error.
- Proposed fix: Continue each operation until all matching keys are processed; paginate the
  private-partition key scan until the inbox is empty.

### B-008 Multi-key ordering is packed into one number and overflows
- Source: Cubic r2, inline 4865732884 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/lunch-poll.tsx:421`.
- Finding: `rankScore` packs several ranking terms into one number. After 1,000 options are added,
  `(1000 - row.order)` goes negative and can outweigh a yellow vote, so the order is no longer
  lexicographic.
- Rule: Views can order by a tuple of keys with a direction for each. Authors do not encode a
  compound order into one scalar.
- Proposed fix: A tuple-style comparison, or a wider, bounded encoding.

### B-009 A view is documented as clock-free and is given the clock
- Source: Cubic r2, inline 4865732970 (cf-review agent, P2). Status: no "addressed" mark.
- Where: `docs/plans/compiled-relational-runtime-explainer.html:707`.
- Finding: The explainer states the invariant "Pure views have no clock". Its example
  `rankedOptionsView` receives the evaluation clock through a binding and uses it to select today's
  votes.
- Rule: The specification states whether a view may take time as a parameter. If it may, the time
  is an explicit, labeled input with defined invalidation. If it may not, such a view is a compile
  error.
- Proposed fix: Keep clock-dependent day selection out of the view, or reconcile the example and
  the invariant if time-parameterized views are intended.

### B-010 A pattern cannot receive a bound query as an input
- Source: seefeldb I1, section 3.
- Where: `crt/src/stdlib/pattern-dsl.ts:535-591` (prototype view interface).
- Finding: A named parameterized view works when the host calls it directly. A consumer pattern
  cannot be given, as an input, a callable that captures a provider's data, accepts the remaining
  query parameters, and returns live rows in an agreed shape. The reviewer's example is
  `Agenda({ query: forRoom })`, where `forRoom` is a closure over `board.entries`.
- Rule: A closure passed between patterns lowers to a verified export plus typed captures, the
  source capability among them. Caller authority is bound at invocation. Row identities are
  preserved, and the result is invalidated after a source edit, a provider replacement, or a grant
  revocation.
- Proposed fix or acceptance test: Two providers with different storage layouts satisfy the same
  signature for an unchanged consumer. `docs/specs/pattern-construction/node-factory-shipping.md` is
  named as the starting point for closure conversion.

### B-011 A message type invented after a pattern ships has no place
- Source: seefeldb I1, section 4.
- Where: `crt/patterns/fabrichat-room.tsx:194-220` (compiled message schema).
- Finding: The compiled FabriChat message schema is closed. A new provider (a poll, a drawing)
  cannot add a message type that an existing room can list, quote, or render.
- Rule: A reader depends on a minimum projection: stable message and room references, ordering,
  and permitted fallback text. A provider keeps its own payload layout. A reader finds a compatible
  verified renderer among the providers it accepts and passes it only the payload and action
  capabilities it may use. Hiding a payload or its existence also limits what the fallback reveals.
- Acceptance test: Install and remove a poll renderer without rebuilding the room. An old room
  lists, quotes, and renders the fallback.

### B-012 Handler arguments supply the author, the time, and the activity sequence
- Source: Cubic r1, inline 4861951769 (cf-review agent, P1). Status: addressed in `085bf95`.
- Where: `crt/patterns/topic-detail.tsx:153`.
- Finding: `authorJson`, `nowIso`, and `lastActivitySeq` are caller-supplied handler arguments. A
  caller can forge the displayed author and manipulate the ordering of comment activity.
- Rule: Identity, time, and sequence come from the authenticated event context that the runtime
  supplies. A handler argument is untrusted data and cannot stand in for any of them.
- Proposed fix: Derive or validate these values from authenticated or runtime state.

### B-013 Handler arguments supply the profile a message is attributed to
- Source: Cubic r1, inline 4861951794 (cf-review agent, P1). Status: no "addressed" mark.
- Where: `crt/patterns/fabrichat-room.tsx:697`.
- Finding: `sendMessage` stores caller-supplied profile attribution without checking that the
  profile represents `callerDid`. A message can appear under another user's profile.
- Rule: Attribution to a principal is bound from trusted state, or its owner is verified before the
  write.
- Proposed fix: Bind the profile from trusted state or verify its owner before writing.

### B-014 Handler arguments assert the caller's clearance
- Source: Cubic r1, inline 4861951642 (P1), status: addressed in `085bf95`; Cubic r1, inline
  4861951535 (P1), status: addressed in `085bf95`.
- Where: `crt/patterns/fabrichat-room.tsx:461`; `crt/patterns/profile-home.tsx:187`.
- Finding: `joinJoinableRoom` trusts a caller-provided `callerHasTeamEng` boolean, so anyone can
  enter a TeamEng-only room. `createProfile` lets any caller set `hasTeamEngClearance: true` on its
  own profile, and Topics and TeamEng rooms read that flag to grant access.
- Rule: A clearance is a kernel-verified fact about the caller. No handler argument and no
  caller-writable row can grant one.
- Proposed fix: Bind the decision to a kernel-verified clearance (the Loom-verified identity path
  is named). If seeding needs the flag, restrict it to a trusted setup handler.

### B-015 A create handler overwrites an existing room when given its capability as a seed
- Source: Cubic r1, inline 4861951469 (P1) and inline 4861951443 (P1). Status: both addressed in
  `085bf95`.
- Where: `crt/patterns/fabrichat-manager.tsx:146`; `crt/patterns/fabrichat-room.tsx:250`.
- Finding: `createRoom` and `openDirectRoom` accept a caller-supplied `seedCap`, derive `roomId`
  from it, and write `RoomAbout`, `Rooms`, and `RoomMembers` without checking whether the room
  exists. Replaying an existing room's capability overwrites that room's metadata and adds the
  caller as `OWNER`.
- Rule: Creation is insert-if-absent and fails on an existing key. Insert and upsert are different
  operations in the language. Identity for a new entity is minted by the system, not derived from a
  caller-supplied seed.
- Proposed fix: `assert(!Rooms.has(roomId), "ROOM_ALREADY_EXISTS", ...)` before the writes in both
  handlers.

### B-016 A create handler overwrites an existing comment when given its id
- Source: Cubic r1, inline 4861951431 (P1). Status: addressed in `085bf95`.
- Where: `crt/patterns/topics.tsx:808`.
- Finding: `addComment` accepts a caller-passed `commentId` and writes without checking for an
  existing row, so a caller can overwrite another comment.
- Rule: Same as B-015. Ids for new rows are minted by the runtime.
- Proposed fix: Reject the write if `TopicComments.has(commentId)`, or always mint the id on the
  server.

### B-017 Sending an inbox offer overwrites another sender's offer
- Source: Cubic r1, inline 4861952032 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/profile-home.tsx:610`.
- Finding: `sendInboxOffer` overwrites any existing inbox row with the same `offerId` in the
  recipient's partition. Nothing checks that the existing offer came from the caller, and `Inbox`
  has no owner column for the runtime to enforce one.
- Rule: A row that several principals can write records its writer, and the runtime enforces that
  only that writer replaces it.
- Proposed fix: Check for an existing offer and reject the send unless the caller is its original
  sender.

### B-018 A statement id omits its issuer, so two issuers collide
- Source: Cubic r1, inline 4861952016 (P2). Status: no "addressed" mark.
- Where: `crt/patterns/topic-detail.tsx:238`.
- Finding: The `prose:` statement id is `"prose:" + topicEntityId + "->" + targetEntityId`. A
  second member who mentions the same target overwrites the first member's cross-reference and its
  `issuerDid`.
- Rule: The key of a statement includes every component that distinguishes one statement from
  another, the issuer among them.
- Proposed fix: Append `"->" + callerDid` to the id.

### B-019 An untrusted pattern module exposes a handler that deletes any row
- Source: Cubic r1, inline 4861951415 (P0). Status: no "addressed" mark.
- Where: `crt/patterns/topics.tsx:1307`.
- Finding: `purgeExistingRow` lets any caller delete any row from any relation, `Topics`,
  `TopicComments`, and `Counters` included.
- Rule: A maintenance or test operation is not a handler of an untrusted pattern module. Every
  handler that mutates a relation states who may call it, and the runtime enforces that.
- Proposed fix: Gate it to a trusted system surface or remove it from the pattern module.

### B-020 A membership handler has no owner check
- Source: Cubic r1, inline 4861951652 (P1). Status: no "addressed" mark.
- Where: `crt/patterns/fabrichat-room.tsx:425`.
- Finding: `configureRoomAccess` lets an untrusted caller grant or revoke any room member. The
  handler has no owner authorization check.
- Rule: A handler that changes access rights requires a system-bound caller and checks that the
  caller holds the right to change them.
- Proposed fix: Require a system-bound caller and enforce `OWNER` access before mutating
  `RoomMembers`.

### B-021 A handler copies a room capability to a caller who cannot access the room
- Source: Cubic r2, inline 4865732793 (P1). Status: addressed in `5ad5615`.
- Where: `crt/patterns/fabrichat-manager.tsx:544`.
- Finding: `setCatalogState` copies `room.roomCap` into the caller's `UserCatalog` row without
  checking access. Any principal who knows a non-joinable or direct `roomId` can call it and read
  the capability back.
- Rule: A capability is copied only to a principal that already holds the access it conveys.
  Knowing an id grants nothing.
- Proposed fix: `assert(effectiveAccessLevel(cleanRoomId, callerDid) !== "NONE", "ROOM_NOT_FOUND",
  "Room not found")` before the write.

### B-022 A directory view exposes direct rooms and their capabilities to non-members
- Source: Cubic r1, inline 4861951827 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/patterns/fabrichat-manager.tsx:323`.
- Finding: A global scan includes direct-room rows with their titles and `roomCap` and never
  checks whether the viewer is a member.
- Rule: A view that returns rows carrying capabilities is restricted to the viewer's own
  membership.
- Proposed fix: Restrict the view to rooms in the viewer's membership or catalog.

### B-023 A per-user preference is written into a shared relation
- Source: Cubic r2, inline 4865732964 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/fabrichat-manager.tsx:582`.
- Finding: `setCatalogState` copies the caller's private saved/archived preference into shared
  `RoomMembers` rows, where other readers can observe it.
- Rule: The scope of a value (session, user, space) is declared in its type, and a write of a
  narrower-scope value into a wider-scope relation is rejected.
- Proposed fix: Keep the state only in `UserCatalog`.

### B-024 A vote is accepted for an option that does not exist
- Source: Cubic r1, inline 4861952100 (P2). Status: addressed in `085bf95`.
- Where: `crt/patterns/lunch-poll.tsx:336`.
- Finding: `castVote` accepts a vote for an option that does not exist or was removed. The orphan
  vote persists and reappears if the same option id is added again.
- Rule: A row that refers to another row has a declared reference, and the runtime rejects a write
  whose target is absent.
- Proposed fix: `assert(Options.has(optionId), "OPTION_NOT_FOUND", ...)`, matching `logVisit`.

### B-025 Removing an option can leave its votes
- Source: Cubic r1, inline 4861952090 (P2). Status: addressed in `085bf95`.
- Where: `crt/patterns/lunch-poll.tsx:289`.
- Finding: `removeOption` deletes the option and leaves its votes when the optional `voteKeysNl`
  argument is omitted, contrary to its doc comment. The votes resurface if the option id is added
  again.
- Rule: Deleting a row removes or invalidates its dependents by a declared rule. It does not
  depend on the caller listing them.
- Proposed fix: Make `voteKeysNl` required, or remove the claim from the doc comment.

### B-026 A hand-maintained index goes stale when its source is edited
- Source: Cubic r1, inline 4861952120 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/topics.tsx:291`.
- Finding: `setBody` leaves stale prose cross-references when an edit removes an `@top/N` mention,
  so `topicBacklinks` no longer reflects the body.
- Rule: Data derived from other stored data is a view that the runtime maintains. Where a handler
  must write it, the handler retracts the old derived rows in the same transaction.
- Proposed fix: Retract prior `prose:` statements before indexing the new mention set.

### B-027 Two handlers duplicate lookup, authorization, and rewrite
- Source: Cubic r1, inline 4861952241 (P3). Status: no "addressed" mark.
- Where: `crt/patterns/profile-home.tsx:688`.
- Finding: `acceptInboxOffer` and `dismissInboxOffer` repeat the same lookup, authorization check,
  and two-branch record rewrite and differ only in `status`.
- Rule: The language lets handlers share a helper that performs reads, checks, and writes
  (see B-005 and B-113), so authorization logic exists once.
- Proposed fix: Extract a helper that takes the new status, and build the `roomId` field once.

---

## Compiler and plan format

### B-028 A conditional expression on a secret runs without the PC label
- Source: Codex bot, inline 4861860165 (P1). See also B-041.
- Where: `crt/src/compiler/lower.ts:2019` (line 2868 at head).
- Finding: A ternary with a side effect is lowered without the `pc_push` protection that
  `#emitIfStatement` uses. `secret.flag ? Public.set('seen', { value: true }) : ''` writes a public
  row or not according to a confidential boolean. The later `select` labels only the expression
  result, which an expression statement discards. A Rust reproduction against the real verifier and
  VM confirmed the sequence is accepted and produces zero or one public writes.
- Rule: Every construct that chooses control flow on a value (if, ternary, `&&`, `||`, `??`,
  loops, early return) raises the PC label for both branches and restores it afterward.
- Proposed fix: Push and restore the condition's PC label around both branches, short-circuit
  expressions included.

### B-029 Policy supplied through an unresolved named constant is silently dropped
- Source: seefeldb R1, "Full CFC remains unverified".
- Where: `crt/src/compiler/lower.ts:8287-8312`.
- Finding: The compiler can omit an integrity floor or a trusted-surface declaration, with no
  diagnostic, when the declaration is given through a named constant it cannot resolve.
- Rule: A policy declaration the compiler cannot resolve and preserve is a compile error.
- Proposed fix: Reject unresolved policy declarations at compile time.

### B-030 Mixed integer and float arithmetic replaces an operand with zero
- Source: Codex bot, inline 4861860179 (P1).
- Where: `crt/src/compiler/lower.ts:2563`.
- Finding: For mixed `i64` and `f64` arithmetic the fallback emits a default `f64` constant in
  place of the operand. A numeric literal without a decimal point is classified `i64`, so `1 + 0.5`
  lowers to `0 + 0.5` and returns `0.5`. Arithmetic between a `number` parameter and an integer
  literal is affected, and subtraction, multiplication, and division repeat the logic.
- Rule: The compiler either compiles an expression with its source semantics or rejects it. It
  never substitutes a default value for an operand it cannot type.
- Proposed fix: Convert the operand numerically, or reject unsupported combinations.

### B-031 A pattern-local type name changes privileged compiler behavior
- Source: seefeldb R1, "A profile-specific type name still changes privileged compiler behavior";
  seefeldb R2, "Authorship and write authority".
- Where: `crt/src/compiler/lower.ts:102-122` and `:6925-6936`; the alias is defined in
  `patterns/system/profile-home/profile-home.tsx:31-41`.
- Finding: `OwnerProtectedProfileWrite` is a local alias defined by the profile pattern. The
  compiler recognizes its spelling alongside three distinct authorization or integrity wrappers and
  lowers all of them to one owner-write flag. Several other CFC wrappers, `Confidential` among
  them, are treated as transparent on this input-lowering path. The reviewer says this limits what
  can be claimed about the ordinary pattern corpus.
- Rule: The compiler has no knowledge of any pattern's names. It implements the generic type and
  policy semantics that the schema generator defines, and it reports a diagnostic for a policy it
  does not support.
- Proposed fix: Use the generic type and policy semantics or issue a diagnostic. B-056 covers the
  loss of meaning.

### B-032 Unsupported callbacks compile to a node the runtime rejects, and the README does not say so
- Source: Cubic r2, inline 4865732811 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/README.md:10`.
- Finding: An unsupported callback still produces a `LegacyCompartmentNode`, which the runtime
  rejects under its default strict isolation. The README omitted this boundary, so a reader could
  not tell which compiled patterns will run.
- Rule: Compilation fails, with a diagnostic, for a pattern the target runtime will refuse to run.
  If a fallback node exists, the plan format and the documentation state it and the mode that
  rejects it.
- Proposed fix: Document the fallback and the strict-mode rejection.

### B-033 The compiler chooses behavior from helper, relation, and column names
- Source: seefeldb R1, "Other name-based compiler choices remain".
- Where: `crt/src/compiler/lower.ts:3542-3546` (helper recognition) and `:3338-3365` (counter
  storage); `crt/test/purity-gate.test.ts:123-139`.
- Finding: The compiler treats helpers named `allocateSeq` and `nextSeq` as counter allocation,
  picks the storage by relation names or a fallback relation, and picks the first integer column
  for the counter. The purity test checks an explicit list of strings, so it does not catch these.
- Rule: Compiled behavior is invariant under renaming a user helper and under reordering unrelated
  table declarations. Special behavior attaches to an imported symbol or an explicit declaration.
- Acceptance test: Rename a user helper or rearrange unrelated table declarations and verify
  identical behavior.

### B-034 Census: callbacks that delete rows are classified as pure
- Source: Cubic r1, inline 4861952153 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/compiler/census.ts:35`.
- Finding: Reactive callbacks containing `.remove()` or `.delete()` are classified as
  direct-lowered although the compiler emits tuple deletion for those methods. A callback counted
  as pure can write state.
- Rule: The set of relation-mutating operations is defined in one place, and the compiler, the
  census, and the purity check all read it.
- Proposed fix: Include all relation-mutating methods in the reactive-write check.

### B-035 Census: identifier-passed callbacks resolve through a file-wide name map
- Source: Cubic r1, inline 4861952145 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/compiler/census.ts:103`.
- Finding: `collectLocalFunctions` loses lexical scope, so a shadowed callback can be classified
  and compiled as the wrong function.
- Rule: Name resolution in the compiler and its tools uses the type checker's symbols and lexical
  scope, never a per-file map of names.
- Proposed fix: Resolve each identifier against its enclosing scope.

### B-036 Census: writes to a local accumulator count as reactive cell writes
- Source: Cubic r1, inline 4861951989 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/compiler/census.ts:395`.
- Finding: `.push` and `.set` on a function parameter are treated as reactive cell writes, so plain
  local accumulators are counted as refactor candidates.
- Rule: A write is classified by the type of its receiver, not by its method name.
- Proposed fix: Add callback parameters to the local bindings, or narrow the check to receivers
  that are not locally declared parameters.

### B-037 Census: disagrees with the compiler about `Date.now()` in handlers
- Source: Cubic r1, inline 4861952184 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/src/compiler/census.ts:485`.
- Finding: The census marks `Date.now()` in a handler as legacy, while `lowerCallback` lowers
  handler and action `date-now` into SSA. Reported legacy and coverage totals do not match the
  compiler.
- Rule: A coverage report is produced by running the compiler's own acceptance check, not by a
  second classifier.
- Proposed fix: Treat that case as lowered.

### B-038 Census: an empty scan reports 100 percent lowered
- Source: Cubic r1, inline 4861952003 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/compiler/census.ts:723`.
- Finding: With no files scanned, `loweredPercentage` is 100, which hides a failed or mis-pointed
  run.
- Rule: A measurement tool fails, or reports no result, when its input is empty.
- Proposed fix: Report 0 for the empty case, or fail when `filesScanned` is 0.

### B-039 Census: nested `defineHandler` and `defineView` bodies are not counted at all
- Source: Cubic r2, inline 4865733011 (P3). Status: no "addressed" mark.
- Where: `crt/src/compiler/census.ts:234`.
- Finding: Four names are excluded from the census walk, but `analyzePatternSource()` never emits
  entries for them. A `defineHandler` or `defineView` body nested in a `pattern()` callback is
  neither counted on its own nor scanned as part of its parent, so its legacy and SSA-control
  reasons vanish.
- Rule: Every executable body in a module is counted exactly once, and a test asserts the total.
- Proposed fix: Exclude only `pattern`, or add matching census entries and a test for them.

---

## VM, verifier, and IR

### B-040 The lattice falls back to numeric id order for a missing pair
- Source: Cubic r1, inline 4861951821 (cf-review agent, P1), status: addressed in `5ad5615`;
  seefeldb I2, item 3 ("Numeric ordering of interned label IDs cannot establish a flow").
- Where: `crt/rust/vm.rs:169` (Cubic); `crt/rust/vm.rs:145-189` (seefeldb).
- Finding: When the lattice table has no entry for a pair of classes, the VM compares their numeric
  ids. `ConfClassInterner` assigns ids in first-intern order, not by confidentiality strength. A
  sparse table can under-label a value or authorize a confidential write.
- Rule: A flow decision uses canonical clauses or kernel-validated lattice entries. A missing entry
  is a refusal. The lattice is validated as complete before execution.
- Proposed fix: Reject missing pairs or validate completeness before execution.

### B-041 The VM accepts a branch on a secret that does not raise the PC label
- Source: Cubic r1, inline 4861951632 (P1). Status: addressed in `5ad5615`. See also B-028.
- Where: `crt/rust/vm.rs:1395`.
- Finding: `BranchIfNot` can branch on a secret condition without affecting the VM's
  program-counter label. A verified function can leak the condition through public control flow.
- Rule: The verifier rejects any function in which a branch is not covered by PC tracking. The
  guarantee belongs to the verifier and the VM and does not depend on the compiler emitting the
  right instructions.
- Proposed fix: Propagate the branch condition into the PC label, or make verification reject
  branches not protected by `PcPush`/`PcPop`.

### B-042 The verifier allocates without a bound
- Source: Cubic r1, inline 4861951757 (P1). Status: addressed in `085bf95`.
- Where: `crt/rust/verifier.rs:470`.
- Finding: `verify_ssa_function` allocates one state cell for every instruction-register pair
  without a size bound. A crafted plan can exhaust WASM memory.
- Rule: Every verifier and loader allocation is bounded by a stated limit that is checked before
  allocating. A plan is untrusted input.
- Proposed fix: Reject or bound the product before allocation.

### B-043 Fuel is charged for keys returned, not entries examined
- Source: Cubic r2, inline 4865732830 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/rust/vm.rs:1436`.
- Finding: The key-scan instruction charges fuel only after scanning and truncating. With
  `limit = 0` it traverses the full overlay for no additional fuel.
- Rule: Fuel is charged in proportion to work performed (entries examined), before or while the
  work is done.
- Proposed fix: Charge fuel for entries examined.

### B-044 `regexExtractAll` matches `^` at every scan offset
- Source: Cubic r1, inline 4861951910 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/verifier.rs:1218`.
- Finding: `regex_extract_all_nfa` rescans from `&chars[offset..]`, so `^` matches at each scan
  offset. `^(a|b)` on `"ab"` returns `"a\nb"` instead of `"a"`.
- Rule: The regular-expression dialect has a written semantics with conformance vectors, and both
  the TypeScript and Rust implementations pass them.
- Proposed fix: Pass the absolute offset into `regex_find_chars` so `AnchorStart` checks the real
  start of the text.

### B-045 `\p{Emoji}` is accepted and evaluated as a different property
- Source: Cubic r2, inline 4865732987 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/verifier.rs:905`.
- Finding: `parse_unicode_property` accepts `Emoji`, but the matcher evaluates it as
  `Extended_Pictographic`. `\p{Emoji}` rejects ASCII digits and `\P{Emoji}` accepts them.
- Rule: A feature that is parsed is implemented with its own semantics, or is rejected at parse
  time.
- Proposed fix: Preserve the property identity and implement its set, or reject `Emoji`.

### B-046 `StrToLower` implements a partial Unicode mapping
- Source: Cubic r1, inline 4861952130 (P2). Status: no "addressed" mark.
- Where: `crt/rust/vm.rs:1072` (line 1345 at head).
- Finding: `lowercase_utf8` uses a finite hand-written range table. Valid uppercase characters such
  as U+10400 are left unchanged.
- Rule: String intrinsics have the complete semantics of the language they are compiled from, and
  the interpreter and every other backend agree on them.
- Proposed fix: Use the runtime's complete Unicode lowercase semantics.

### B-047 The Rust and TypeScript type checks disagree on CRDT text
- Source: Cubic r1, inline 4861952167 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/core_types.rs:82`.
- Finding: `matches_ssa_type` does not treat `CrdtText` as `Utf8`, so Rust tuple reads reject every
  CRDT-text slot. The TypeScript runtime accepts them.
- Rule: Type compatibility is defined once, and every implementation runs shared vectors against
  it.
- Proposed fix: Add the compatibility arm so `TupleGet` matches the TypeScript runtime.

### B-048 The verifier checks one function, not a bundle
- Source: seefeldb I2, "What is still missing", item 1.
- Where: `crt/rust/verifier.rs:411`.
- Finding: The Rust verifier checks a single function. A field load is not checked against
  evidence that its input is a row of the expected schema, that the field UID exists at the
  recorded type and nullability, or that the writer's descriptor maps that UID to the right
  physical slot. The reviewer's prototype exercised an older descriptor with reordered slots.
- Rule: A whole-bundle verifier carries row types across query edges, exported views, and handler
  arguments, and checks callback signatures, slot writes, and declared effects at their use sites.
  Field access is by UID through a checked descriptor.
- Proposed fix: As in the rule; then give the Topics projection a descriptor-checked row.

### B-049 The IR has no typed calling convention and no stated transaction semantics
- Source: seefeldb I2, item 4.
- Where: IR and VM as a whole.
- Finding: The prototype uses tagged registers. The IR does not define typed copies, control-flow
  merges, scalar locals, or the lifetime of string and row views, and it does not say what a
  suspended read or a retry preserves.
- Rule: The IR has explicit typed copies and control-flow merges, scalar locals, bounded string and
  row views with defined lifetimes, and a persistent handle to a verified function. The
  specification says how a suspended read or a retry preserves the snapshot, locals, labels,
  logical fuel, staged writes, and outbox identities.
- Proposed fix: As in the rule.

### B-050 Direct compilation to Wasm was not faster and more than doubled the module
- Source: seefeldb I2, measurement table.
- Where: reviewer's local prototype on top of `c42dbdfdc6`.
- Finding: Medians on an Apple M5 Max, shared interpreter / direct Wasm / direct Wasm with static
  CFC simplifications: fresh host to first Topics surface 98.87 / 97.84 / 104.47 ms; active top-50
  after a committed title edit 4.51 / 4.45 / 4.44 ms; durable vote commit 0.85 / 0.93 / 1.02 ms;
  module size 126 / 328 / 323 KiB. The run used 120 topics, 30 measured rounds in rotating order,
  identical viewer permissions, and separate SQLite WAL stores with full durability.
- Rule: A second backend is adopted only after a measurement that separates the gain from type
  information from the gain from fewer host crossings, against the same reads and durable writes.
- Proposed fix: Measure a persistent function handle alone, then batched projection, before
  shipping larger binaries.

### B-051 The interpreter should stay the default and the oracle; native code needs isolation
- Source: seefeldb I2, opening and item 4.
- Where: design level.
- Finding: The reviewer recommends keeping the shared interpreter as the default, giving authors a
  stricter checkable TypeScript subset, and making the checked IR the contract for either backend.
  The open gaps are what a field read means, what a function may observe or change, and what the
  host must establish before compiled code runs. Native deployment has no isolation boundary for
  memory and host calls.
- Rule: The checked IR is the single contract. Every backend is tested differentially against the
  interpreter for rollback, Unicode indexing, numeric edge cases, and replay. A native backend runs
  inside a stated isolation boundary.
- Proposed fix: As in the rule.

---

## Labels and CFC

### B-052 A row label joins every slot's confidentiality, so a public field of a mixed row is refused
- Source: seefeldb I1, section 1.
- Where: `crt/src/runtime/plan-bundle-runtime.ts:1822-1867` (seed labeling);
  `crt/src/ivm/demand-ivm.ts:5522-5558` (projection).
- Finding: A row with public existence, a public title, and a staff-only note was seeded. A
  compiled `scan(Posts).map(p => ({ title: p.title }))` refused a non-staff reader with
  `UNCLEARED_CONTRIBUTING_STRATUM`, and audited cleared mode returned zero rows. Knowing the row id
  made no difference. Seeding joins each slot's confidentiality into the derived row label, and
  projection keeps it.
- Rule: The label of what determines a row's existence and membership is computed separately from
  the label of each requested value. A result carries the labels of the predicates, links, join
  keys, ordering, and control flow actually used, and of nothing else. A change of this kind is
  classified against the CFC specification first (B-150).
- Acceptance test: Two viewers, locally and through a companion. Both get the public title. Only
  staff reads the note. A title list filtered or ordered by the note still protects membership or
  rank. A secretly existing row stays undisclosed on a known-key lookup. Strict counts and audited
  cleared counts are compared as separate observations.

### B-053 There is no static CFC judgment per observation and per effect
- Source: seefeldb I2, item 2.
- Where: `crt/patterns/topics.tsx:1494-1519` (Topics query, as the example).
- Finding: For `!r.archived` at public entry, the confidentiality of the result is the join of the
  argument, the archived slot, and the traversed link, and it influences filter membership even for
  an excluded row. Joins reveal absence, and top-K and counts reveal ordering and membership. The
  prototype does not track these separately from payload labels. In the reviewer's prototype,
  static facts discharged two branch checks in the Topics projection and eight in the vote handler.
  Two paths reaching a branch at the same control-stack depth can carry different labels, so depth
  alone cannot justify erasing a check.
- Rule: The compiler produces a static judgment for each observation and each effect. Membership,
  absence, ordering, and count labels are tracked separately from payload labels. Integrity is
  tracked independently: exact-copy evidence is preserved, and value-bound evidence is dropped when
  a transformation invalidates it.
- Proposed fix: As in the rule.

### B-054 Static CFC proofs have no trusted boundary
- Source: seefeldb I2, item 3.
- Where: `crt/rust/vm.rs:145-189`.
- Finding: Nothing defines which component may trust a compile-time flow proof, or what a
  specialization is bound to. Numeric ordering of interned label ids cannot establish a flow
  (B-040).
- Rule: For each flow the system proves it from checked premises, rejects a contradiction, or emits
  a runtime guard for the missing evidence. Live labels, caller authority, grant expiry, and write
  or outbox ceilings keep their runtime checks. Each specialization is bound to its verified
  function, schemas, CFC rules, and target ABI. Precision beyond what the trusted execution profile
  permits requires a specification proof.
- Acceptance test: The team-only topic. An authorized reader sees it. A visitor gets an audited
  subset in cleared mode and a refusal on an all-rows request.

### B-055 An authored clause cannot express alternatives or expiry
- Source: seefeldb R2, "Audience and expiry"; seefeldb R2 inline 4866642788.
- Where: `crt/src/stdlib/pattern-dsl.ts:138-143` (inline at `:141`);
  `crt/src/runtime/plan-bundle-runtime.ts:3671-3701` (bundle loading).
- Finding: "Alice or Bob, until Friday" needs one clause with two alternative principals and a
  separate expiry clause. The interner supports both. The bundle declaration accepts a list of
  strings and interns them as independent requirements, so naming Alice and Bob requires both.
- Rule: The authored bundle preserves a clause's alternatives and typed atom parameters. Everything
  the specification's label representation can express, an author can declare and the plan format
  can carry.
- Acceptance test: "Alice or Bob, until Friday." Check both readers separately, again after expiry,
  and again after reopening the store.

### B-056 Authorship, represented principal, and authorized writer collapse into one flag
- Source: seefeldb R2, "Authorship and write authority"; seefeldb R1 (same code, see B-031).
- Where: `crt/src/compiler/lower.ts:102-122` and `:6925-6936`. Main's types are in
  `base/api/cfc.ts:1006-1054`.
- Finding: A profile written by Alice can represent Bob. Main expresses authorship, represented
  principal, and authorized writer independently. The compiler turns all three wrappers into an
  owner-write flag and unwraps `Confidential` and `RequiresIntegrity` on this path.
- Rule: The plan format carries each CFC authoring type with its own meaning. No wrapper is
  silently transparent.
- Proposed fix: Compile structured atoms, clauses, guard parameters, and evidence bindings into a
  portable policy representation, and reject a declaration the compiler cannot preserve (B-070).

### B-057 A handler's integrity floor is a bare string without parameters
- Source: seefeldb R2, "Authorship and write authority".
- Where: `crt/src/stdlib/pattern-dsl.ts:335-341`. Main's prompt-slot binding is in
  `base/api/cfc.ts:792-809`.
- Finding: Handler floors take strings. On main a prompt-slot requirement can bind a source, role,
  kernel, surface, and value digest. Naming the family alone leaves those parameters unspecified.
- Rule: An integrity requirement is a structured atom with typed parameters, and all of them reach
  enforcement.
- Proposed fix: As in B-056.

### B-058 The integrity classifier marks hereditary summaries as value-bound
- Source: seefeldb R2, "Atom propagation"; seefeldb R2 inline 4866642796.
- Where: `crt/src/cfc/integ-record.ts:156-171` (inline at `:164`).
- Finding: The reviewer called the PR's classifier with `IntegritySummary` for each of its three
  bases, and it returned `value-bound` for all three. The specification's registry makes
  `consumed-inputs` and `integrated-history` hereditary, so that evidence should survive a
  computation over qualifying inputs. Main's store classifier has the same conservative fallback,
  while its exchange guard checks the basis.
- Rule: Atom propagation classes follow the specification's atom registry for every basis, and a
  test covers each basis at the classifier and on a derived output.
- Acceptance test: Add cases for all three bases at the classifier and on a derived output.

### B-059 `ExternalIngest` is treated as provenance although the specification binds it to the bytes
- Source: seefeldb R2, "Atom propagation".
- Where: both runtimes (no line given for the PR).
- Finding: Both main and the PR treat `ExternalIngest` as provenance. The specification binds it to
  the admitted bytes. On main this is a documented deviation.
- Rule: A rewrite either implements the specification's classification or records the deviation in
  its conformance statement.
- Proposed fix: None stated beyond noting the deviation.

### B-060 The boundary check cannot receive a purpose restriction or a consumed intent id
- Source: seefeldb R2, "Evidence at a boundary".
- Where: `crt/src/cfc/trust-gate.ts:1068-1079`.
- Finding: The PR supplies sink class, sink name, and field role to a boundary rule. A purpose
  restriction and a consumed intent id cannot reach the rule through this interface. The reviewer
  notes that main has documented gaps of its own here (memory delivery, served sink enforcement).
- Rule: The boundary context carries every field that the specification's boundary validation
  names.
- Proposed fix: As in B-056.

### B-061 A discharge matches its reference and ignores its digest
- Source: seefeldb R2, "Evidence at a boundary".
- Where: `crt/src/cfc/trust-gate.ts:1108-1122`.
- Finding: The discharge type has a digest, but its check matches only the reference. An approval
  of one version of a document cannot establish approval of its current contents.
- Rule: Evidence about a mutable entity binds the version or content digest it was given for, and
  the check compares it with the current one.
- Acceptance test: Approve a document, edit it, and verify the approval no longer satisfies the
  rule.

### B-062 A discharge for one value satisfies a rule for another
- Source: Cubic r1, inline 4861951777 (cf-review agent, P1). Status: addressed in `085bf95`.
- Where: `crt/src/cfc/trust-gate.ts:1085` (line 1143 at head).
- Finding: The loop applies every unconsumed discharge without matching its `valueRef` to the value
  being checked.
- Rule: A discharge applies only to the value it names.
- Proposed fix: Pass the checked value reference into the boundary check and accept only matching
  discharges. B-061 is the remaining gap at head.

### B-063 The commit path omits the entity and write sequence that the evidence registry needs
- Source: seefeldb R2, "Evidence at a boundary"; Cubic r1, inline 4861951855 (cf-review agent, P1,
  status: addressed in `5ad5615`).
- Where: `crt/src/runtime/plan-bundle-runtime.ts:1303-1314` (commit input);
  `crt/src/cfc/integ-record.ts:695` (floor check).
- Finding: The ordinary commit path does not pass the entity and current write sequence that the
  low-level evidence registry uses. Cubic found that the floor check accepted every value-bound
  atom when no slot context or witness registry was available, so recovery and migration could
  satisfy a required floor with an unverified or stale claim.
- Rule: A value-bound atom counts toward a floor only when its binding to the current slot and
  write sequence validates. Every path that checks a floor (commit, recovery, migration) supplies
  that context, and its absence is a refusal.
- Proposed fix: Count value-bound atoms only when the binding validates.

### B-064 The expiry clock skips deadlines scheduled within the current tick
- Source: Cubic r1, inline 4861951872 (P2). Status: Cubic marks it addressed in `5ad5615`. Spot
  check at `c42dbdfdc6`: the early return is still present at `crt/src/cfc/conf-interner.ts:737-742`.
- Where: `crt/src/cfc/conf-interner.ts:708`.
- Finding: `advanceTo` returns early whenever the clock is still in the last processed tick.
  A target scheduled after that call with a deadline already passed stays scheduled until the next
  tick.
- Rule: An expired label is never observable as live. Scheduling a deadline at or before the
  current tick expires it immediately.
- Proposed fix: Drain the heap on every call and skip only work that is redundant.

### B-065 Promoting a ceiling-only class does not invalidate cached joins
- Source: Cubic r2, inline 4865732954 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/cfc/conf-interner.ts:331`.
- Finding: Joins computed before a promotion can stay excluded from `dataClassIds` after both
  operands become data labels.
- Rule: Every cache over the label lattice names the state it depends on and is invalidated when
  that state changes.
- Proposed fix: Clear the join caches on promotion, or recompute and promote cached results.

### B-066 An atom's propagation class can disagree with the slice it was stored in
- Source: Cubic r1, inline 4861951977 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/cfc/integ-record.ts:407`.
- Finding: `internAtom` ignores `propagationClass` when the atom already exists, so `atomClassOf`
  can disagree with the slice `internRecord` placed it in.
- Rule: Interning the same key with conflicting attributes is an error.
- Proposed fix: Reject a conflicting class, or record the class per slice.

### B-067 An interned integrity record exposes its mutable storage
- Source: Cubic r1, inline 4861951664 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/cfc/integ-record.ts:502`.
- Finding: `recordOf()` returns the backing `Uint32Array`s. A caller can rewrite an interned record
  and change later floor checks.
- Rule: Interned security records are immutable to every caller.
- Proposed fix: Return defensive copies or hide the backing arrays.

### B-068 A list of clause digests bypasses the confidentiality ratchet
- Source: Cubic r1, inline 4861951784 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/src/cfc/trust-gate.ts:462`.
- Finding: `exemptionClauseDigests` bypasses the ratchet without a validated route-2b exemption. A
  caller can drop a stored confidentiality clause and still get `allowed: true`.
- Rule: There is one exemption mechanism, it is scope-checked, and no caller-supplied parameter
  duplicates it.
- Proposed fix: Remove the digest bypass and rely on the canonical scope-checked `input.exemption`.

### B-069 A grant query without a resource matches every grant of the owner
- Source: Cubic r1, inline 4861951714 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/cfc/trust-gate.ts:539`.
- Finding: An omitted `resource` becomes a wildcard over every grant for the owner. The runner's
  resolver on main answers point queries only.
- Rule: A grant lookup names a concrete resource. A missing field in an authorization query is a
  refusal.
- Proposed fix: Reject queries without a concrete resource before iterating the ledger.

### B-070 Authored policy needs a portable representation, checked against the specification on both runtimes
- Source: seefeldb R2, closing paragraph of "CFC expressiveness"; seefeldb R1 ("Full CFC remains
  unverified").
- Where: design level.
- Finding: The compiled pattern interface loses policy distinctions that the specification and the
  PR's own evaluator can represent (B-055 to B-061). Three CFC suites (57 steps) and the compiler
  lowering suite (16 steps) pass on this head and do not detect the loss.
- Rule: Structured atoms, clauses, guard parameters, and evidence bindings compile into a portable
  policy representation. A declaration the compiler cannot preserve is rejected. Expected decisions
  come from the specification.
- Acceptance test: Run the same authored examples through handlers and derived views on both
  runtimes. Check who can read before and after expiry, restart, revocation, and an edit to a
  previously approved document.

### B-071 Label meanings are not persisted across a restart
- Source: seefeldb R1, "Full CFC remains unverified".
- Where: `crt/src/runtime/plan-bundle-runtime.ts:3588-3606` (label recovery).
- Finding: On the runtime-identical parent commit, an authorized reader of a dynamically joined
  A-and-B label received one row before SQLite was closed and a refusal after it was reopened.
- Rule: The meaning of every label id that stored data refers to is durable and is recovered
  before any read is decided.
- Acceptance test: Write under a dynamically joined label, reopen the store, and verify the same
  reader gets the same decision.

### B-072 A single-use grant is consumed before the decision succeeds
- Source: Cubic r1, inline 4861951733 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/cfc/trust-gate.ts:555`.
- Finding: The resolver permanently consumes a single-use grant before the boundary decision
  succeeds, so a failed or rejected attempt burns a valid grant.
- Rule: Consumption of evidence is staged in the surrounding transaction and commits only with the
  accepted operation.
- Proposed fix: Stage consumption with the transaction.

### B-073 A viewer-relative check is cached without the viewer in the key
- Source: Cubic r1, inline 4861951745 (P1). Status: addressed in `5ad5615`.
- Where: `crt/src/cfc/trust-gate.ts:1711`.
- Finding: The Stage 2 cache key omits the viewer identity and the trust closure, and TrustGate
  resolution depends on both.
- Rule: The key of a memoized security decision contains every input of the decision.
- Proposed fix: Include an identity and trust-context key, or disable memoization for
  viewer-relative checks.

### B-074 A public counter reveals the volume of team-only comments
- Source: Cubic r2, inline 4865732863 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/topic-detail.tsx:401`.
- Finding: The shared `comment_seq` counter lives in the public `Counters` relation and is
  incremented for team-only comments. Any space member can read `nextValue` and infer how many team
  comments exist.
- Rule: A counter or sequence carries the label of the writes that advance it, and the runtime
  rejects a confidential write that advances a less confidential counter.
- Proposed fix: Store the sequence under a team-classed counter, or derive `createdMs` without a
  public global counter for team topics.

### B-075 Authority is not rechecked when a reference is dereferenced
- Source: seefeldb R2, "Check authority at dereference".
- Where: design level; the specification section is `cfc/17-addressing-and-storage.md`, lines
  36-48.
- Finding: A public room id can stay public, while selecting a room from a private membership list
  can disclose membership. A remembered id must still respect current authority after revocation.
  An approval of the contents of a mutable entity must bind the version approved. The prototype
  does not state these rules.
- Rule: Holding an id conveys no authority. Authority is checked at dereference against current
  grants, and the label of a selection includes the label of the list it was selected from.
- Acceptance test: Revoke a grant and dereference a remembered id; select a room from a private
  membership list and check the label of the selection.

---

## Store and commit

### B-076 A new action after a restart reuses the previous action's entity id and overwrites it
- Source: seefeldb R1, "The restart overwrite reproduced on this exact head"; seefeldb R2,
  "Separate a new action from a retry".
- Where: `crt/src/runtime/plan-bundle-runtime.ts:974-980` (default event id counter);
  `crt/rust/vm.rs:1155-1165` (derived entity id).
- Finding: A first topic was created and both space databases were closed. A second topic was
  created after reopening them under the same author. Both handler returns carried the same entity
  id, and the topics table contained only the second title. The default event id is an in-memory
  counter that restarts.
- Rule: Each new action gets a durable ingress id. A caller-provided retry key is scoped to its
  caller and target. The handling receipt is recorded with the effects.
- Acceptance test: Two sends of "hello" create two messages. Redelivering the first send after
  reopening reproduces its original outcome. A restart followed by a new write preserves both
  identities.

### B-077 Three different constructions mint ids under the prefix `of:fid1:`
- Source: seefeldb R2, "Causal identity"; seefeldb R2 inline 4866642803.
- Where: `crt/rust/vm.rs:1155-1178` (inline at `:1166`); `crt/src/runtime/entity-id.ts:78-90`;
  `crt/demo/seed.ts:659-675`. Main: `base/data-model/src/value-hash/ValueHasher.ts:174-210`.
- Finding: Main hashes canonical, type-tagged Fabric values with SHA-256 and encodes unpadded
  base64url. The PR's live VM hashes the event, domain, and mint ordinal with BLAKE3 and emits 16
  bytes as hex. The snapshot importer's fallback hashes the space, textual cause, and operation
  index with BLAKE3 and emits 32 bytes as base64url. All three use `fid1`.
- Rule: A hash-version tag names exactly one construction: canonical typed input bytes, digest
  length, and text encoding, with shared vectors for TypeScript, Rust, WASM, and import. Existing
  `fid1` addresses stay resolvable. The choice of hash algorithm is separate from the choice of
  what counts as the same entity.
- Proposed fix: Keep the existing format for `fid1`. If measurements justify BLAKE3, specify and
  mint a distinct `fid2` with one encoding and cross-runtime vectors.

### B-078 Entity causes are not chosen by application semantics
- Source: seefeldb R2, "Choose causes by application semantics".
- Where: design level; main's rules are in `docs/specs/computed-cell-identity.md:119-148`.
- Finding: The prototype derives ids from an event counter and a mint ordinal. The reviewer lists
  what main preserves: keyed children, distinct identity for duplicate occurrences, refusal of an
  upgrade when stored state would move ambiguously, and independent version identities for code and
  cached plans.
- Rule: A message derives from its admitted event and stable creation site. A one-vote-per-user
  vote is keyed by poll and voter. A persistent child cell derives from its parent, kind, and
  binding. Physical keys for SQLite joins and indexes stay private.
- Acceptance test: An unrelated allocation, a keyed reorder, and an upgrade on populated data.

### B-079 A partial final WAL frame makes the whole store unopenable
- Source: Codex bot, inline 4861860227 (P2).
- Where: `crt/src/store/mmr-slotted-store.ts:2653`.
- Finding: If a crash or a failed append leaves a partial final WAL frame, the unconditional decode
  throws on the truncated header or payload and aborts construction of the store. Earlier synced
  commits become inaccessible. `commitGroup` can perform several `writeSync` calls before
  `syncDataSync`, so an interrupted append produces this state, and neither `#openAndRecover` nor
  `#replayWalTail` has a recovery path.
- Rule: Recovery proceeds to the last complete authenticated frame and truncates an incomplete
  tail before allowing appends. Corruption of a complete frame is still rejected.
- Acceptance test: Truncate the log at every byte offset of the last frame and reopen.

### B-080 A trusted witness without a key is accepted on an unkeyed digest
- Source: Codex bot, inline 4861860210 (P1).
- Where: `crt/src/store/security-planes.ts:803`.
- Finding: When `witnessKeys` is omitted or has no entry for a trusted witness, verification
  accepts a publicly computable, unkeyed BLAKE3 digest as that witness's signature. The payload
  excludes `witnessId`, so the same digest can be submitted under enough trusted ids to meet the
  quorum and lift `confirmRecoverySuffix` for an arbitrary sequence and root.
- Rule: Every counted witness is verified with an authenticated key, a missing key is a refusal,
  and the signed payload includes the witness's identity.
- Proposed fix: Require authenticated verification for every counted witness and reject missing
  keys.

### B-081 The tuple encoder ignores a slot's declared id
- Source: Cubic r1, inline 4861951959 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/core_types.rs:700`.
- Finding: `encode_binary_tuple` writes each slot at its vector position and ignores
  `TupleSlotMeta.slot_id`, while `read_binary_tuple_slot` looks slots up by `slot_id`.
- Rule: An encoder rejects any input its decoder would read differently.
- Proposed fix: Return an error when `slot_id` differs from the index.

### B-082 A write sequence of 2^48 or more is silently truncated
- Source: Cubic r1, inline 4861951920 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/core_types.rs:703`.
- Finding: Sequence values at or above 2^48 are truncated by the hi16 field, and the encoder writes
  corrupt metadata.
- Rule: Every fixed-width field in a storage format has a stated range, and the encoder rejects a
  value outside it.
- Proposed fix: Return an error when `last_slot_write_seq >> 48 != 0`.

### B-083 Every codec failure reports the same message
- Source: Cubic r2, inline 4865732855 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/lib.rs:103`.
- Finding: `CodecError` was changed from carrying a per-site message to a unit struct. Invalid
  tuple magic, an unknown opcode, and a truncated buffer all surface as "binary wire codec error".
- Rule: A decode error states which check failed. A size budget is not a reason to remove the
  reason unless the specification says so.
- Proposed fix: Restore the message payload, or document why the detail was dropped.

### B-084 `ByteWriter::with_capacity` discards its capacity
- Source: Cubic r1, inline 4861952284 (P3). Status: addressed in `085bf95`.
- Where: `crt/rust/core_types.rs:439`.
- Finding: The capacity hint is ignored, which forces repeated reallocation in the tuple and frame
  encoders.
- Rule: A parameter that a function accepts is used.
- Proposed fix: `Vec::with_capacity(_cap)`.

### B-085 The package adds a hand-written BLAKE3
- Source: Cubic r1, inline 4861952195 (cf-review agent, P2). Status: no "addressed" mark.
- Where: `crt/rust/lthash.rs:30`.
- Finding: `lthash.rs` contains a hand-written BLAKE3 compression and XOF implementation alongside
  the package's existing canonical BLAKE3 use.
- Rule: Core machinery (hashing, serialization, identity) has one implementation. New code uses
  the established one.
- Proposed fix: Use the established Rust BLAKE3 implementation and keep only the LtHash lane
  arithmetic here.

### B-086 The LtHash accumulator is a multiset and is documented as a set
- Source: Cubic r1, inline 4861952260 (P3). Status: addressed in `5ad5615`.
- Where: `crt/rust/lthash.rs:391`.
- Finding: Repeated `add_element` calls count each time, and removing an absent element silently
  skews the digest. The doc comment implied set semantics.
- Rule: The specification states whether a state digest is over a set or a multiset and what
  removing an absent element does.
- Proposed fix: Say "multiset" in the doc comment.

### B-087 The hash's known-answer test does not reach the multi-chunk merge
- Source: Cubic r1, inline 4861952077 (P2). Status: addressed in `5ad5615`.
- Where: `crt/rust/lthash.rs:442`.
- Finding: The official vector covers two chunks, so the stack-merge loop in
  `add_chunk_chaining_value` and multi-entry `finalize_xof` are never exercised.
- Rule: Known-answer vectors exercise every structural branch of a cryptographic implementation.
- Proposed fix: Add a vector of three or more chunks, or cross-check a multi-KB input against
  `@noble/hashes` blake3.

### B-088 A hash inner function is forced out of line without a measurement
- Source: Cubic r2, inline 4865732892 (P2). Status: no "addressed" mark.
- Where: `crt/rust/lthash.rs:40`.
- Finding: `g` was changed from `#[inline]` to `#[inline(never)]`. That forces 56 out-of-line
  calls per compression, with state in memory and bounds-checked indexing, and slows every BLAKE3
  and LtHash call.
- Rule: A change that trades speed for binary size states the budget in a comment and reports the
  throughput before and after.
- Proposed fix: If the `< 128 KiB` wasm budget requires it, say so in a comment and measure
  `add_element` throughput before and after.

---

## Views and incremental maintenance

### B-089 An aggregate feeding a top-K returns an empty result
- Source: Codex bot, inline 4861860191 (P1).
- Where: `crt/src/ivm/demand-ivm.ts:1875` (line 2583 at head).
- Finding: For `scan -> aggregate -> top_k`, the aggregate branch updates its state and never
  publishes output to `outDeltasByOp`. The downstream top-K receives no input and returns an empty
  result when contributing rows exist. The compiler accepts this path:
  `.aggregate(...).orderBy(...).limit(...)` builds exactly this graph, and `#evaluateTier2`
  evaluates only the root operator.
- Rule: Every operator composition the compiler accepts is executed correctly, and a composition
  the engine cannot execute is rejected at compile time. Each accepted composition is tested
  against full recomputation.
- Proposed fix: Implement downstream propagation with the right clearance semantics, or reject the
  composition.

### B-090 A top-K view woken from a checkpoint reports the wrong winner
- Source: seefeldb R1, "Checkpoint wake can produce the wrong winner from correct SQLite data".
- Where: `crt/src/ivm/demand-ivm.ts:1245-1286` (candidate truncation) and `:1340-1363` (wake);
  claim at `docs/plans/compiled-relational-runtime.md:243`.
- Finding: A compiled top-1 view over 257 rows with scores 0 through 256 was correct before and
  right after park and wake. Lowering the 256 highest rows to negative scores made the unchanged
  row at 0 the true winner. The woken view reported -1, and a fresh runtime on the same database
  returned 0. The checkpoint keeps at most `max(4K, 256)` candidates and the wake code treats them
  as sufficient. The bounded-heap figure therefore depends on a correctness condition that the
  benchmark does not test.
- Rule: Bounded view state is exact. When a discarded row could enter the window, the view refills
  from authoritative data or continues through an ordered index.
- Acceptance test: Full recomputation and a woken top-K agree after updates to all saved
  candidates.

### B-091 A per-user view stays stale after a write to a relation it reads indirectly
- Source: seefeldb R1, "The invite as seen by two browsers".
- Where: `crt/patterns/fabrichat-room.tsx:1873-1902` (access-dependent catalog);
  `crt/src/ivm/demand-ivm.ts:1995-2009` (invalidation classification).
- Finding: Alice added Bob to a fresh non-joinable room. Bob's browser received FabriChat sequence
  2 and still showed "No rooms in this catalog view." Clicking Refresh gave the same result, and
  the catalog stayed empty after Bob accepted an invitation. The room filter consults membership
  indirectly, and another branch of the graph scans the same relation. The membership row was on
  disk: a restart recovered it.
- Rule: Invalidation tracks every relation a view reads, through helpers, filters, and every
  branch of the graph. A view's result after any committed write equals full recomputation.
- Acceptance test: A cross-session invite from a fresh room reaches the recipient's visible room
  list without a restart.

### B-092 The first read of a top-50 view visits the whole history
- Source: seefeldb R1, table row 1; seefeldb inline 4866328565 (attached to the skipped review
  6272382330).
- Where: claim at `docs/plans/compiled-relational-runtime.md:261`;
  `crt/benchmarks/faithful-patterns-bench.ts:629-642`.
- Finding: The plan claims strictly history-independent work for a top-50 Topics board. The first
  synthetic board pull visited 152 rows for 100 topics and 1,052 for 1,000. On a 4,222-topic board
  the first two samples took 419 ms and 344 ms (full scan, `frontierHit=false`). A read after one
  `submitTopic` at about 9,230 topics took 307 to 385 ms each time. A second viewer's first read
  took 552 to 659 ms. The room view's first read took 476 ms at 10,000 messages against 31 ms at
  100.
- Rule: A claim of history-independent cost holds for the first read, the read after a write, and
  a new viewer's first read, and is stated in rows visited as well as time.
- Proposed fix: See B-115 for the measurement. The view needs an index or maintained state that a
  write and a new viewer do not discard.

---

## Runtime host and API

### B-093 The request chooses the acting principal
- Source: seefeldb R1, "Full CFC remains unverified" and "The invite as seen by two browsers".
- Where: `crt/demo/server.ts:830-849`.
- Finding: Demo requests select the acting principal, and the stock demo supplies selectable
  identities. Authorization checks in handlers therefore run against an identity the client names.
- Rule: The host binds the principal of every dispatch to independently authenticated evidence. No
  request field selects it.
- Proposed fix: Bind the principal to independently authenticated evidence.

### B-094 The host sends the encoded function on every call
- Source: seefeldb I2.
- Where: `crt/src/vm/wasm-vm.ts:1766-1795` (execution encoder).
- Finding: Across 33 rounds including warmups, every mode sent 4,574 execution frames totaling
  16.1 MB. The current ABI resends the encoded function with each call.
- Rule: The host loads and verifies a function once and calls it through a persistent handle. The
  ABI supports batched calls.
- Proposed fix: A persistent function handle, measured alone, and then batched projection.

### B-095 The demo seeder swallows handler failures
- Source: Cubic r2, inline 4865732909 (P2). Status: addressed in `5ad5615`.
- Where: `crt/demo/seed.ts:419`.
- Finding: A catch hides every seed-handler failure, so the demo can start with missing or
  inconsistent starter data and report a successful startup.
- Rule: A host reports an unexpected dispatch error. Setup code does not catch errors it cannot
  name.
- Proposed fix: Propagate unexpected dispatch errors.

---

## Across spaces and servers

### B-096 A refused foreign read is reported to the consumer as success with zero rows
- Source: seefeldb I1, section 2.
- Where: `crt/src/runtime/plan-bundle-runtime.ts:2682-2750` (foreign read path).
- Finding: The wish path requests cleared mode. With the producer's default forbidden skip policy,
  the producer returned `SKIP_POLICY_FORBIDDEN` and the consumer reported success with zero rows. A
  consumer asking whether a required approval exists gets a wrong answer.
- Rule: The agreed row mode and completeness requirement travel with the call. An authoritative
  consumer receives a policy-safe refusal when completeness cannot be established. Only a consumer
  that declares optional enrichment accepts partial results.
- Acceptance test: A genuinely empty source and a refused read give different results.

### B-097 A missing companion reads as an empty relation
- Source: seefeldb I1, section 2.
- Where: `crt/src/runtime/plan-bundle-runtime.ts:2682-2750`.
- Finding: When the companion that should provide a foreign source is absent, the consumer sees an
  empty relation.
- Rule: A missing binding is an error distinct from an empty source.
- Acceptance test: A missing binding fails; a genuinely empty source returns zero rows.

### B-098 A foreign row is imported by position when a field name is missing
- Source: seefeldb I1, section 2.
- Where: `crt/src/runtime/plan-bundle-runtime.ts:2682-2750`.
- Finding: When a field name is missing from an exported row, the importer can take the value at
  that position.
- Rule: The exported schema is validated at binding time for field identity, type, optionality,
  and key semantics. An incompatible export fails the binding.
- Acceptance test: Reordered fields and an incompatible export.

### B-099 A left join cannot tell an absent match from a present empty one
- Source: seefeldb I1, section 2.
- Where: join semantics (no line given).
- Finding: The agenda left-joins its reminders, and an absent reminder and a present empty reminder
  are not distinguished in the result.
- Rule: A left join keeps a match indicator or a nullable result wherever the two cases have
  distinct meanings.
- Proposed fix: As in the rule.

### B-100 The foreign adapter rebuilds slot labels from the row label and local declarations
- Source: seefeldb I1, section 1.
- Where: `crt/src/runtime/plan-bundle-runtime.ts:2770-2848` (foreign slot conversion).
- Finding: The adapter rebuilds each imported slot from the exported row label, the consumer's
  local declarations, and a reconstructed writer identity. Per-slot integrity and provenance from
  the source do not cross.
- Rule: Per-slot integrity and provenance are preserved across local projections and foreign
  views.
- Acceptance test: The mixed-author case, where Alice's name stays visible and Bob's unverified
  avatar is redacted, gives the same result through a companion.

### B-101 A foreign query transfers and scans the whole source
- Source: seefeldb I1, section 3, "Measure physical work at both ends".
- Where: `crt/src/runtime/plan-bundle-runtime.ts:1537-1560` (consumer pull).
- Finding: With two matching rows held fixed, the in-process companion returned 100 rows from a
  100-row board and 10,000 from a 10,000-row board, and the subset pull visited 100 and 10,000
  rows. A separate producer lookup for one id visited one row at both sizes.
- Rule: Parameters and projected fields are forwarded to the source. The provider has an indexed
  path for the predicate, and eligible joins run on the side that owns the data.
- Acceptance test: Repeat both provider layouts with an unchanged consumer and count rows visited,
  records crossing the boundary, and bytes on a remote run.

### B-102 Replacing a space actor leaves its label translations in other actors' caches
- Source: Cubic r1, inline 4861951802 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/actor-pool.ts:824`.
- Finding: After a space actor is replaced, its source-label translations remain cached in other
  actors. A reused `ConfClassId` can then be interpreted with the previous actor's clauses.
- Rule: A label id is meaningful only within the store that interned it. A cached translation is
  keyed by the identity and generation of its source and is dropped when the source is replaced or
  unregistered.
- Proposed fix: Invalidate that space's source entries across all cached local actors.

### B-103 A public result skips the integrity check at a cross-space boundary
- Source: Cubic r1, inline 4861951688 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/federation/actor-pool.ts:1001`.
- Finding: A guard skips `checkBoundary` when `joinedConf` is public, so a boundary with
  `requiredIntegAtoms` returns rows without a valid integrity witness.
- Rule: Confidentiality and integrity are checked independently. No value of one short-circuits the
  other.
- Proposed fix: Run the boundary check for every candidate.

### B-104 A foreign integrity id is looked up in the local table
- Source: Cubic r1, inline 4861951811 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/actor-pool.ts:1005`.
- Finding: The boundary check interprets the foreign tuple's table-local integrity id in the local
  actor's `IntegRecordTable`. It can check the wrong record or throw.
- Rule: Table-local ids never cross a space boundary. Crossing data carries canonical records, or
  the ids are translated before any check.
- Proposed fix: Translate the foreign integrity record into the local table before calling
  `checkBoundary()`.

### B-105 Cross-space redaction leaves labels embedded in capability values
- Source: Cubic r1, inline 4861951674 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/federation/actor-pool.ts:1154`.
- Finding: Redaction rewrites headers and slots and preserves embedded capability labels. A target
  read can carry raw source `linkConfId` and `linkIntegId` metadata past `reference` redaction.
- Rule: Redaction and reminting cover every place a label can occur, recursively, values nested in
  capabilities included.
- Proposed fix: Recursively remint and redact capability values before storing them.

### B-106 A cross-space notice commits directly to the tuple store
- Source: Cubic r1, inline 4861951701 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/federation/actor-pool.ts:1225` (line 1516 at head).
- Finding: The statement-notice path commits directly to `TupleStore`, bypassing target
  authorization and CFC validation. A caller can supply a tuple and default `actorDid` to the source
  DID, bypassing the target relation's policy.
- Rule: There is one commit path into a space, and every write, local or cross-space, goes through
  its authorization and CFC checks.
- Proposed fix: Route notices through the target's security and statement commit path.

### B-107 The notice path and the shared verifier disagree about an empty writer list
- Source: Cubic r2, inline 4865732925 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/actor-pool.ts:1373`.
- Finding: Cross-space notices reject an empty `writeAuthorizedPrincipals`, while
  `verifyCommitAttempt` allows any authenticated statement writer when the list is empty.
- Rule: An authorization rule is implemented once and called from every path. The meaning of an
  empty list is specified.
- Proposed fix: Permit empty lists here, or rely on the shared verifier.

### B-108 A receipt freshness check is documented as a minimum and implemented as exact
- Source: Cubic r1, inline 4861952224 (P3). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/actor-pool.ts:267`.
- Finding: The doc says `expectedHeadSeq` accepts a minimum. `verifyReceiptFresh` accepts only an
  exact match.
- Rule: The specification states whether a freshness check is exact or a lower bound, and the code
  and its comment agree.
- Proposed fix: Change the doc to "exact", or implement the minimum check.

### B-109 Independent authentication and federation are unverified
- Source: seefeldb R1, "The invite as seen by two browsers".
- Where: demo server as a whole.
- Finding: The two-browser test used one local demo server with selectable identities over HTTP and
  WebSocket. It tests rendered interaction and cross-session delivery. It does not test
  independent authentication or federation between servers.
- Rule: Claims about cross-space or cross-server behavior are backed by a test with separately
  authenticated principals and separate servers.
- Proposed fix: None stated beyond naming the gap.

---

## Client, rendering, and trusted actions

### B-110 The host builds and verifies its own gesture evidence
- Source: seefeldb R1, "Full CFC remains unverified".
- Where: `crt/src/runtime/plan-bundle-runtime.ts:2395-2433`.
- Finding: On a protected dispatch the host constructs its own gesture evidence and then verifies
  it, defaulting trust to true and dwell time to 420 ms. No evidence originates from a trusted
  surface.
- Rule: Gesture evidence is produced by the trusted rendering surface and verified by a component
  that did not produce it. Absent evidence is a refusal, and no field has a permissive default.
- Proposed fix: Bind the gesture to independently authenticated evidence.

### B-111 An imported UI component compiles to an empty element with no diagnostic
- Source: seefeldb I1, section 4, "Statically imported UI parts".
- Where: `crt/src/compiler/lower.ts:4975-5100` (JSX lowering).
- Finding: Compiling `<NoticeCard label="Shift changed" />` emitted an empty element named
  `NoticeCard` and reported nothing. The compiler does not resolve the imported pattern, bind its
  props, or compile its template.
- Rule: A JSX element that names an imported pattern is resolved, its props are bound, and its
  template is compiled or linked. An unresolved component is a compile error.
- Acceptance test: A display-only card, and two vote buttons bound to different options. Reorder
  the cards and verify that their targets, session drafts, and trusted gesture bindings still
  belong to the right instances.

### B-112 Adding a room member writes membership and sends no invitation
- Source: seefeldb R1, "The invite as seen by two browsers".
- Where: `crt/patterns/fabrichat-room.tsx:730-799` (room action);
  `crt/patterns/profile-home.tsx:717-760` (inbox accept).
- Finding: Alice entered Bob's DID and clicked Add Member. She saw Bob in the participant list. Bob
  received no inbox offer: his Profile inbox showed zero offers. Only a separate call to the
  Profile send-offer handler made the invitation appear. The reviewer separates three outcomes: the
  membership write succeeded, the room action omitted the notification, and the recipient's query
  stayed stale (B-091).
- Rule: A user action's full visible outcome, on every affected user's screen, is part of its
  acceptance test. The test runs in two separate browser sessions.
- Acceptance test: A cross-session invite from a fresh room to the recipient's visible room.

---

## Effects

### B-113 Effects are not inferred through helpers, and time and entropy have no defined source
- Source: seefeldb I2, "Close the executable call graph and infer effects through helpers".
- Where: authoring language and compiler (see also B-034).
- Finding: Listed under "what I would tighten": effects are not inferred through helpers, so a
  view that reaches a write or an external sink through a helper gets no diagnostic. Time, entropy,
  and asynchronous replies have no single typed entry point.
- Rule: The compiler infers each function's effects through its helpers. A view that reaches a
  write or an external sink gets a diagnostic at the call site. Time and seeded entropy come from
  the event context. An asynchronous reply arrives as a typed event.
- Proposed fix: As in the rule.

### B-114 Reactive writes and external effects have no migration target
- Source: seefeldb I1, section 5, row "Reactive writes and external effects".
- Where: design level.
- Finding: Listed as a migration gap. Existing patterns perform durable writes from reactive code
  and start external work such as generated art.
- Rule: Each durable write maps to its initiating event or to a sponsored rule. An external effect
  has a committed request, defined retry and cancellation behavior, and a durable result.
- Acceptance test: Reopen or retry partway through and verify that the intended effect is applied
  once.

---

## Benchmarks and measurement

### B-115 The headline read time is a result-cache hit
- Source: seefeldb inline 4866328565 (attached to the skipped review 6272382330); seefeldb R1,
  table row 1.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:632` (line 805 at head; R1 cites `:629-642`).
- Finding: The loop times the same read seven times with no write between samples, so the median
  is a cache hit. On a 4,222-topic board the samples were 419 ms and 344 ms, then five at 0.3 to
  0.8 ms (`frontierHit=true`). The third identical pull visited one row at both 100 and 1,000
  topics. The "0.986x" history ratio compares one cache hit with another. With seven samples,
  `p95Ms` in `summarizeMs` is the maximum.
- Rule: A benchmark reports the first read, the read after a write, and a new viewer's first read
  as headline rows. A repeated identical read is a separate labeled row. Rows visited are reported
  beside wall time. A 95th percentile is reported only from a few hundred samples.
- Proposed fix: As in the rule. The cost itself is B-092.

### B-116 The vote-burst speedup compares different workloads at different endpoints
- Source: seefeldb R1, table row 2; Cubic r3, inline 4865780552 (P2, no "addressed" mark).
- Where: `crt/benchmarks/faithful-patterns-bench.ts:918-942`; `crt/benchmarks/lunch-poll-slice.ts:915-952`;
  baseline `patterns/integration/lunch-poll-vote-burst.bench.ts:195-227`; `crt/README.md:81`.
- Finding: The claim is 195 to 254 times faster for a 100-vote burst. The candidate performs 100
  sequential dispatched writes and stops before the first view query. The baseline fires 100
  concurrent votes and waits for their exact rows on all ten replicas. The lower-level figure of
  about 1,000 times commits prepared deltas and pulls one local tally. The 11.6 s baseline on main
  ran with rejected commits and server execution off. The harness times the whole burst once per
  invocation and takes a median only over single-vote samples.
- Rule: A ratio between two systems is published only when both run the same workload to the same
  consumer-visible endpoint (here, the last browser showing the right winner), under stated
  conditions, with the same number of repetitions.
- Proposed fix: Reconcile the figure and state the baseline's conditions, or drop the ratio. Repeat
  the whole burst to get a median.

### B-117 The same speedup is stated as four different numbers
- Source: Cubic r3, inline 4865780552 (P2). Status: no "addressed" mark.
- Where: `crt/README.md:81`; `docs/plans/compiled-relational-runtime-explainer.html`; PR
  description.
- Finding: The lunch-poll speedup appears as `195x-254x` in the README, `~1,000x` and `>1,500x` in
  the explainer, and `479x` in the PR description.
- Rule: A published figure has one source of record, and every document cites it.
- Proposed fix: Reconcile the headline figure.

### B-118 Refreshed tables sit beside stale figures in the same document
- Source: Cubic r3, inline 4865780564 (P2). Status: no "addressed" mark.
- Where: `docs/plans/compiled-relational-runtime-explainer.html:1423` and other chapters.
- Finding: The Chapter 5 paragraph says 300.9 KiB and 30.82 B/row while the new badge and table say
  308.3 KiB and 31.57 B/row. Also stale: the Chapter 2 badge (126.56 KiB, 117 Fns, 1.125 MiB), the
  Chapter 8 badge and text (247.4 MiB RSS), and the mobile navigation option (16 lessons).
- Rule: Figures in a document are generated from one data file, or a check fails when a figure
  appears with two values.
- Proposed fix: Update every figure to match the refreshed tables.

### B-119 The "cached detail" comparison times three reads against one
- Source: seefeldb R1, table row 3.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:648-663` (three reads) and `:797-805` (header
  alone).
- Finding: The claim is 132 to 154 microseconds for cached Topics detail against 326 to 333. The
  pre-archive timer reads the header, comments, and links. The post-archive timer reads only the
  header.
- Rule: The two sides of a comparison perform the same operations.
- Proposed fix: Compare the complete detail through both paths.

### B-120 The wire-size ratio compares a computed string length with captured traffic
- Source: seefeldb R1, table row 4.
- Where: `crt/benchmarks/heap-profile-slice.ts:822-831`; baseline in
  `docs/history/development/performance/2026-09-cf-cli-topics-board-cost.md:27-47`.
- Finding: The claim is a 1,213 times smaller wire size for the Topics survey. The candidate takes
  the UTF-8 size of three fields per synthetic row and makes no network request. The historical CLI
  captured 24.7 MB of incoming protocol traffic to return 58 KB of output.
- Rule: A wire-size figure is a capture of the bytes on the wire, for the same selection and the
  same authorization, on both sides.
- Proposed fix: Capture both wire streams.

### B-121 The benchmark compiles six bundles and runs four
- Source: Cubic r2, inline 4865732945 (P2). Status: no "addressed" mark.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:515` (line 619 at head).
- Finding: `topic-detail` and `fabrichat-manager` are compiled and never mounted or exercised, and
  the report and documentation read as covering six.
- Rule: A report names exactly what was executed.
- Proposed fix: Mount and exercise both, or scope the report to the four mounted runtimes.

### B-122 Any exception counts as a CFC refusal
- Source: Cubic r2, inline 4865732844 (P2). Status: addressed in `5ad5615`.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:815`.
- Finding: Each CFC flag is set by any exception from `dispatchHandler`, so an unrelated error
  reads as a correct rejection.
- Rule: A test or benchmark that expects a refusal asserts the specific refusal code and rethrows
  anything else.
- Proposed fix: As in the rule.

### B-123 A sequence-number delta is reported as a count of WAL writes
- Source: Cubic r2, inline 4865733000 (cf-review agent, P2). Status: no "addressed" mark.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:944` (line 1277 at head).
- Finding: The value is a `headSeq()` delta. It tracks space-sequence advancement and does not
  inspect SQLite WAL frames, yet it supports a claim of zero WAL writes.
- Rule: A metric is named for what it measures.
- Proposed fix: Rename it, or instrument WAL activity.

### B-124 The seed is smaller than the scale the report states
- Source: Cubic r2, inline 4865732935 (P2). Status: addressed in `5ad5615`.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:951`.
- Finding: `existingVoteCount` assumes every sample adds a durable row. The ten-key cast loop
  clears repeated same-color votes, so with `sampleIterations > 10` the seed falls short of 10,000
  while the report claims that scale.
- Rule: A benchmark reads back and reports the actual size of the state it measured.
- Proposed fix: Count durable rows, or constrain the option.

### B-125 Memory growth is measured from a late baseline
- Source: Cubic r2, inline 4865733006 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:1197`.
- Finding: `wasmLinearMemoryGrowthBytes` is documented as growth across the run. Its baseline is
  taken after compilation, Topics, Lunch Poll, and earlier chat work.
- Rule: A "growth across the run" figure takes its baseline before the first phase.
- Proposed fix: Capture the initial WASM memory length before those phases.

### B-126 A provided snapshot is reported as synthetic
- Source: Cubic r2, inline 4865732994 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:614`.
- Finding: A caller-provided snapshot is always reported with source `synthetic`.
- Rule: A report records the provenance of its input data.
- Proposed fix: Add a `provided` source value, or accept the snapshot's own provenance.

### B-127 Seed timestamps describe two different instants
- Source: Cubic r2, inline 4865733018 (P3). Status: addressed in `5ad5615`.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:1167`.
- Finding: The seeded `sentAtIso` is in 2026 and `sentAtNsec` is in 2025, and the nanosecond value
  loses precision as a double.
- Rule: Two encodings of one instant derive from one value, and nanosecond counts use integer
  arithmetic.
- Proposed fix: Derive both from one `Date`, or build the nanoseconds with `BigInt`.

### B-128 A unit test asserts a 1 ms timing threshold and fails
- Source: seefeldb R1, "Checks".
- Where: `crt/test/slices/topics-slice.test.ts:54-60`.
- Finding: The Topics suite's parked-catch-up median limit is 1 ms. It measured 1.027 ms in the
  package run and 1.134 ms in an isolated rerun.
- Rule: A correctness test does not assert wall-clock time. A performance bound is checked in a
  benchmark with a stated machine and tolerance, or in logical units such as rows visited.
- Proposed fix: None stated; the reviewer separates these from the deterministic failures.

### B-129 A historical benchmark record cites a file that does not exist
- Source: Cubic r1, inline 4861951885 (P2). Status: addressed in `5ad5615`.
- Where: `docs/history/development/performance/2026-12-08-in-process-benchmark-baseline.md:135`.
- Finding: The record cites `patterns/integration/fabrichat-setup.bench.ts`, which is not in the
  repository, so the FabriChat numbers cannot be reproduced.
- Rule: A benchmark record names the committed file and the command that produced each number.
- Proposed fix: Correct the path or drop the reference.

### B-130 Performance was compared before correctness was established
- Source: seefeldb R1, "Future-run acceptance tests"; seefeldb I2, "What I'd build next".
- Where: process level.
- Finding: R1 asks that old and new performance be compared after the correctness tests pass. It
  ties two published figures to correctness: the bounded heap comes with a correctness condition
  the benchmark misses (B-090), and the importer changes the correctness of the benchmark's initial
  state (B-137). I2 asks for a strict checker run before further speed work.
- Rule: Old and new performance are compared at the same consumer-visible endpoint, and only after
  the correctness acceptance tests pass.
- Proposed fix: As in the rule.

---

## Migration and parity with existing patterns

### B-131 The compiled Lunch Poll lets a non-member vote and auto-joins them
- Source: seefeldb I1, section 5, row "App-level eligibility and mutation parity".
- Where: `crt/patterns/lunch-poll.tsx:795-808`; original test at
  `patterns/apps/lunch-poll/main.test.tsx:329-352`.
- Finding: The existing Lunch Poll hides voting from a profiled viewer who has never joined, and
  its handler ignores their vote. In the compiled version the button is present and `castVote`
  auto-joins. One vote moved the roster from 1 to 2 and the green tally from 0 to 1.
- Rule: A ported pattern passes the original pattern's tests, both headlessly and through the
  rendered control.
- Acceptance test: Run the original outsider case headlessly and through the button, alongside the
  joined voter's same-color toggle.

### B-132 Shared writable inputs and aliases have no equivalent
- Source: seefeldb I1, section 5, row 1.
- Where: existing composition at
  `patterns/dev/factory-outputs/lot-with-coordinator-demo/main.tsx:63-95`.
- Finding: Listed as a migration gap. Existing patterns pass one writable cell to two children,
  as the Lot Watch and coordinator pair does.
- Rule: Both children bind to the same stable, system-minted entity reference, with explicit write
  rights or an owner command.
- Acceptance test: Port the Lot Watch and coordinator pair. Edit through either authorized child,
  observe through the other, and repeat using a reference retained before the edit.

### B-133 Collections, attachments, and nested values lose what callers observe
- Source: seefeldb I1, section 5, row 2.
- Where: `patterns/system/fabrichat/schemas.tsx:228-245` (FabriChat attachments).
- Finding: Listed as a migration gap. Existing callers observe membership, order, and live item
  identity of collections, and field-level demand and labels of nested values.
- Rule: Membership, order, and live item identity are represented explicitly wherever a caller
  observes them. Independently observable fields keep field-level demand and labels.
- Acceptance test: Duplicates, moving an item, deleting a linked file, and losing permission to
  read it.

### B-134 Session, user, and space scope are not carried end to end
- Source: seefeldb I1, section 5, row 3.
- Where: design level.
- Finding: Listed as a migration gap: scope is not carried from the pattern type through storage
  and rendering. B-023 is one case found by another reviewer.
- Rule: Scope is part of the pattern type and is enforced in storage and in rendering.
- Acceptance test: Two tabs for one user and a second user. Drafts stay per session, preferences
  follow the user across reopen, and shared changes reach both authorized users.

### B-135 Existing pieces and schema evolution have no path
- Source: seefeldb I1, section 5, row 5.
- Where: design level.
- Finding: Listed as a migration gap: how a populated piece survives a code change, and how old
  consumers, outstanding references, and grants keep working.
- Rule: Field and entity identities are stable, exports are versioned, and old data has an explicit
  migration or bridge.
- Acceptance test: Reopen a populated piece after a code change. Exercise an old consumer,
  outstanding references and grants, defaults for old rows, and a historical receipt whose recorded
  values must stay fixed.

### B-136 Callback-lowering coverage does not measure whether patterns can be ported
- Source: seefeldb I2, "What I'd build next"; seefeldb I1, closing paragraph.
- Where: `crt/src/compiler/census.ts` as the existing metric.
- Finding: The census counts callbacks the lowerer accepts. It does not count whole modules in
  which every reachable callback is accepted, and it cannot measure composition interfaces (bound
  queries, UI linking, foreign refusal, open message types).
- Rule: Migration readiness is reported per whole module, with each rejected expression and its
  typed rewrite published, and composition is covered by end-to-end fixtures.
- Proposed fix: Run a strict checker over all six authored modules and publish each rejected
  expression with its rewrite. Count whole modules separately from the callback census.

### B-137 The snapshot importer and the live handler produce different backlinks
- Source: seefeldb R1, "Historical input and live input can give different backlinks" (by
  inspection).
- Where: `crt/demo/seed.ts:891-943` (import); `crt/patterns/topics.tsx:1152-1161` and `:345-371`
  (live path).
- Finding: The importer collects all active comments' mentions into one set per topic, uses the
  topic author as issuer, and takes the excerpt from the topic body. The live comment handler
  supplies the comment id, the writer, and the comment text. Two people mentioning the same target
  can collapse into one imported backlink attributed to the topic author. This changes the
  correctness of the benchmark's initial state.
- Rule: Imported state equals the state produced by replaying the same source events through the
  authored handlers.
- Acceptance test: Compare canonical ids, authors, and excerpts after importing and after replaying
  identical source events.

### B-138 Snapshot import resets id counters
- Source: Cubic r2, inline 4865732919 (P2). Status: addressed in `5ad5615`.
- Where: `crt/demo/seed.ts:980`.
- Finding: Import resets `link_seq` and `comment_seq`, so the next `addLink` or `addComment` starts
  at sequence 1 and can reuse an imported id.
- Rule: An import leaves every allocator past the highest imported id. B-076 covers the general
  identity rule.
- Proposed fix: Seed both counters from the imported ids before committing the snapshot.

### B-139 The bridge imports a legacy value that looks like a capability as a real one
- Source: Cubic r1, inline 4861951548 (P1). Status: addressed in `085bf95`.
- Where: `crt/src/federation/bridge-membrane.ts:379`.
- Finding: A legacy cell value with `kind: "cap"` is imported as a kernel capability. The
  membrane's WeakMap guarantee is bypassed, and a plain `v2` JSON object gains `v3` capability
  authority with an arbitrary right and target.
- Rule: Authority never arises from the shape of data. A capability enters only through the
  kernel's own mint, and legacy values always take the data path.
- Proposed fix: Drop the `isCapabilityRef` branch.

### B-140 The bridge's ratchet baseline defaults to public
- Source: Cubic r1, inline 4861952062 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/bridge-membrane.ts:865` (line 893 at head).
- Finding: When `priorDeclaredPolicies` is omitted or lacks a `docId`, the baseline defaults to
  PUBLIC. Any confidentiality is then accepted, a downgrade included, so the monotonicity check
  (CFC section 8.12.1) is vacuous.
- Rule: A missing baseline in a monotonicity check is a refusal.
- Proposed fix: Derive the baseline from the clone store, or reject documents with no baseline.

### B-141 The bridge's link address is not readable by legacy consumers
- Source: Cubic r1, inline 4861952112 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/bridge-membrane.ts:158`.
- Finding: `BridgeCellProxy.$link` emits `/<space DID>/of:...`. Legacy consumers expect `/of:...`.
- Rule: A compatibility bridge emits addresses that the reference parser of the old format
  accepts, and a test proves it.
- Proposed fix: Emit `/${handleId}` and keep `targetSpaceDid` in its own field.

### B-142 The snapshot fingerprint is not injective
- Source: Cubic r1, inline 4861951835 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/bridge-membrane.ts:812`.
- Finding: The replacer maps `1n` and the string `"1n"` to the same fingerprint, although a
  `collab_op` without `collabText` migrates them to different text.
- Rule: A fingerprint is computed over an injective canonical encoding, the repository's existing
  value hash.
- Proposed fix: Use an injective canonical encoding for snapshot values before hashing.

### B-143 Migration aborts on a bigint
- Source: Cubic r1, inline 4861952045 (P2). Status: addressed in `5ad5615`.
- Where: `crt/src/federation/bridge-membrane.ts:904`.
- Finding: `JSON.stringify(doc.value)` throws on BigInt, unlike the fingerprint and cutover
  serialization, which use a bigint replacer. One bigint in a snapshot document aborts the whole
  migration.
- Rule: Migration uses one serializer for every step, and it accepts every value the old store can
  hold.
- Proposed fix: Use the same replacer here.

### B-144 A view is not scoped to its room
- Source: Cubic r1, inline 4861951460 (P1). Status: no "addressed" mark.
- Where: `crt/patterns/fabrichat-room.tsx:1422`.
- Finding: `roomMessagesWindow` returns the 50 newest messages from every room, so a room view can
  show messages from other rooms and direct messages.
- Rule: A ported view returns the same rows as the original for the same viewer and parameters,
  and a test with two rooms proves it.
- Proposed fix: Scope the view by `roomId` before taking the top 50.

### B-145 A view is not scoped to its topic
- Source: Cubic r2, inline 4865732977 (cf-review agent, P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/topic-detail.tsx:568`.
- Finding: `activeTopicComments` filters only removed rows, so the repeat displays comments from
  every topic, even after a backlink changes `topicId`.
- Rule: Same as B-144; view parameters are bound through the repeat.
- Proposed fix: Filter by the selected topic and bind that id through `cf-each` params.

### B-146 The room directory keeps the 50 oldest rooms
- Source: Cubic r2, inline 4865732799 (cf-review agent, P1). Status: addressed in `5ad5615`.
- Where: `crt/patterns/fabrichat-manager.tsx:660`.
- Finding: `visibleRoomsView` keeps the 50 oldest rooms, so newer rooms disappear from the
  directory once more than 50 qualify.
- Rule: A windowed view states its order and direction, and a test with more rows than the window
  checks which rows remain.
- Proposed fix: `.topK("createdNsec", "desc", 50)`.

### B-147 A profile picture can no longer be cleared
- Source: Cubic r2, inline 4865732836 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/profile-home.tsx:376`.
- Finding: `editProfile` lost its `clearPicture` input. The picture branch always keeps
  `existing.picture` when no new picture is supplied.
- Rule: A port keeps every input of the original handler or records the removal as a decision.
- Proposed fix: Reinstate a clear-picture input, or confirm the removal.

### B-148 A zero-length picture is stored as a picture
- Source: Cubic r1, inline 4861952174 (cf-review agent, P2). Status: no "addressed" mark.
- Where: `crt/patterns/profile-home.tsx:242` (line 269 at head).
- Finding: A zero-length `picture` value is persisted in `Profiles` instead of leaving the picture
  unset.
- Rule: A port keeps the original's treatment of empty values (see B-003).
- Proposed fix: Treat zero-length `picture` values as absent.

### B-149 The mention pattern lost its word boundary
- Source: Cubic r2, inline 4865732873 (P2). Status: addressed in `5ad5615`.
- Where: `crt/patterns/topic-detail.tsx:272`.
- Finding: The new mention regex drops the word-boundary guard, so `stop/3` or `subtop/3` create
  false `top/N` cross-references.
- Rule: A port keeps the original's matching rules, and the original's tests run against it.
- Proposed fix: `"(^|[^A-Za-z0-9_/])@?top/[1-9][0-9]*"`, with the digits extracted by
  `regexExtract(token, "[1-9][0-9]*")`.

---

## Repository conventions and process

### B-150 CFC changes must be classified against the specification first
- Source: seefeldb I1, section 1; seefeldb I2, item 3; seefeldb R2, header.
- Where: `docs/development/cfc-spec-correspondence.md`; `docs/specs/cfc-conformance-statement.md:14-29`.
- Finding: The label changes the reviewers propose (per-observation labels in B-052, static proofs
  in B-054) alter what CFC decides. Each must be classified against the specification and get a
  ruling and proof. R2 compared the PR with CFC spec `9c9e96d0`; the conformance statement on main
  pins `239fc839`, which adds a result-wiring section to that baseline.
- Rule: Any new CFC decision is classified under the correspondence procedure and gets a ruling
  and proof before it is relied on. The rewrite states which specification commit it conforms to.
- Proposed fix: Classify each change and obtain a ruling and proof for any new decision.

### B-151 The reviewer recommends requesting changes and keeping Phase 0 open, with named gates
- Source: seefeldb R1, opening and "Future-run acceptance tests"; seefeldb R2, closing; seefeldb
  I1, closing.
- Where: process level.
- Finding: The reviewers do not accept the prototype as finished. They name the gates a next
  attempt must pass.
- Rule: The next run's acceptance criteria are, in the reviewers' words: (1) keep the TSX-only
  ranking mutation as positive evidence; (2) a cross-session invite from a fresh room to the
  recipient's visible room; (3) a restart followed by a new write that preserves both identities;
  (4) agreement between full recomputation and a woken top-K after updates to all saved candidates;
  (5) authored CFC decisions, interoperability of full addresses, and preservation of user state
  across retries, restart, and upgrades; (6) the title-only two-viewer test and the foreign-refusal
  test as first gates, then the two-board agenda for bound queries and pushdown, then a poll card
  inside an unchanged FabriChat room for UI linking and open message types.
- Proposed fix: As listed.

### B-152 The committed WASM contains absolute local paths
- Source: Cubic r1, inline 4861951897 (P2). Status: addressed in `5ad5615`.
- Where: `crt/scripts/build-wasm.ts:23` (line 64 at head).
- Finding: The build embeds absolute source paths such as `/Users/<name>/...` in the committed
  `.wasm`. The output is not reproducible across checkouts and leaks a local path.
- Rule: A committed build artifact is reproducible from the repository and contains no path from
  the machine that built it.
- Proposed fix: Add `--remap-path-prefix` and rebuild the artifact.

### B-153 The README documents a `pattern` signature the package does not expose
- Source: Cubic r1, inline 4861952274 (P3). Status: addressed in `085bf95`.
- Where: `crt/README.md:46`.
- Finding: The README shows a two-parameter generic `pattern<Input, Output>(...)`. The package
  exposes a single `Out` parameter.
- Rule: API shown in documentation is type-checked against the package.
- Proposed fix: Remove the generic syntax or document the actual parameter.

### B-154 The README points at the wrong directory for the pattern modules
- Source: Cubic r1, inline 4861952210 (P3). Status: no "addressed" mark.
- Where: `crt/README.md:54`.
- Finding: A bullet points readers to `src/patterns/` for the TSX pattern modules. They are in the
  package's top-level `patterns/`; `src/patterns/` holds the TypeScript implementations.
- Rule: A path cited in documentation resolves.
- Proposed fix: Point at `patterns/` and `src/patterns/` separately, and drop the
  `pattern<Input, Output>` wording unless it describes these files.

### B-155 An explainer example calls a function with the wrong arguments
- Source: Cubic r2, inline 4865733026 (P3). Status: no "addressed" mark.
- Where: `docs/plans/compiled-relational-runtime-explainer.html:724`.
- Finding: The Topics example calls `syncProseMentions` with the wrong arity and argument order, so
  it does not represent the source.
- Rule: Code shown in documentation is extracted from, or checked against, the source.
- Proposed fix: Pass `teamOnly, callerDid, body ?? "", "body"` after `topicCap`.

### B-156 An explainer example is not valid TypeScript
- Source: Cubic r2, inline 4865733055 (P3). Status: addressed in `5ad5615`.
- Where: `docs/plans/compiled-relational-runtime-explainer.html:790`.
- Finding: In the Lunch Poll code tab, the `pollWinnerView` arrow function has only a comment as
  its body.
- Rule: A code block in documentation compiles, or is labeled as pseudocode.
- Proposed fix: Show a valid abbreviated implementation or label the fragment as pseudocode.

---

## Positive findings

### B-157 Application logic moved into authored TSX, proven by a mutation test
- Source: seefeldb R1, opening and "Future-run acceptance tests".
- Where: `crt/patterns/lunch-poll.tsx:412-445` (board rule) and `:514-546` (winner rule).
- Finding: With the same SQLite votes and the same host and WASM binary, changing only Lunch
  Poll's red-vote ranking term in the TSX reversed the board order and switched the winner from
  Tacos to Ramen.
- Rule: Application behavior is determined by the authored pattern source alone. Keep a
  source-only mutation test as evidence.
- Keep: "Keep the TSX-only ranking mutation as positive evidence."

### B-158 The relational prototype is worth keeping
- Source: seefeldb R2, closing.
- Where: design level.
- Finding: "I would keep the relational prototype," with authored CFC decisions, interoperable
  addresses, and preserved user state as the criteria for the next run.
- Rule: None; a recommendation.
- Keep: The relational approach.

### B-159 Durable membership survives a process restart
- Source: seefeldb R1, "The invite as seen by two browsers".
- Where: FabriChat room membership.
- Finding: The earlier process-restart check recovered Bob's `WRITE` membership from disk.
- Rule: Committed writes are recovered after restart.
- Keep: The restart check as a test.

### B-160 Cross-session delivery and compiled handlers work in two real browsers
- Source: seefeldb R1, "The invite as seen by two browsers".
- Where: `crt/demo/server.ts`; `crt/patterns/profile-home.tsx:717-760`.
- Finding: Two isolated Chrome sessions connected to one local demo server over HTTP and
  WebSocket. Setup created two profiles and a room using the compiled handlers. Bob's browser
  received the new FabriChat sequence. An offer sent through the Profile handler appeared live in
  Bob's open inbox, and his Accept click changed the displayed status to "accepted".
- Rule: Keep a two-browser test of rendered interaction.
- Keep: The delivery path; B-091 and B-112 are the defects found on top of it.

### B-161 The package type-checks and its suites pass
- Source: seefeldb R1, "Checks"; seefeldb R2, "CFC expressiveness".
- Where: `crt/` test suites.
- Finding: Package type checking passed. The package test run passed 32 suites and 309 steps, apart
  from the timing assertion in B-128. Three CFC suites (57 steps) and the compiler lowering suite
  (16 steps) passed on this head.
- Rule: None.
- Keep: The suites; B-070 says what they do not detect.

### B-162 The label interner already represents alternatives and expiry
- Source: seefeldb R2, "Audience and expiry".
- Where: `crt/src/cfc/conf-interner.ts`.
- Finding: The interner supports clause alternatives and expiry. The loss is in the declaration
  and the bundle (B-055), not in the evaluator.
- Rule: None.
- Keep: The interner's clause model.

### B-163 Explicit DSL policy manifests work
- Source: seefeldb R1, "A profile-specific type name still changes privileged compiler behavior".
- Where: `crt/src/stdlib/pattern-dsl.ts`.
- Finding: The reviewer notes that explicit DSL manifests work; the limit is on ordinary pattern
  types (B-031).
- Rule: None.
- Keep: Explicit manifests as the working path.

### B-164 Two independently compiled producers satisfy one unchanged consumer
- Source: seefeldb I1, opening.
- Where: reviewer's fixture at `c42dbdfdc6`.
- Finding: One shift board stored notices in one relation. Another joined room assignments to
  captions. Both exposed the same notice shape. The unchanged agenda selected the two night-shift
  notices and left-joined its own reminders, the notice with no reminder included.
- Rule: A consumer depends on an exported row shape, not on the provider's storage layout.
- Keep: This fixture as the starting point for the composition contract (B-010, B-101).

### B-165 A named parameterized view works, and a keyed producer lookup visits one row
- Source: seefeldb I1, section 3.
- Where: `crt/src/stdlib/pattern-dsl.ts:535-591`.
- Finding: A named parameterized view works when the host calls it directly. A producer lookup for
  one id visited one row at both 100 and 10,000 rows.
- Rule: None.
- Keep: Parameterized views and keyed lookup.

### B-166 A repeated identical read is served from cache with the same result
- Source: seefeldb R1, table row 1.
- Where: `crt/benchmarks/faithful-patterns-bench.ts:629-642`.
- Finding: The third identical board pull visited one row at both 100 and 1,000 topics and returned
  the same 50-row window. The warm median establishes that cache reuse works.
- Rule: None.
- Keep: Report it as its own labeled row (B-115).

### B-167 Cleared and mixed-author label cases behave correctly
- Source: seefeldb I1, section 1; seefeldb I2, item 3.
- Where: reviewer's fixtures.
- Finding: The staff reader got the title in the title-only fixture. In the existing mixed-author
  case, Alice's name stays visible and Bob's unverified avatar is redacted. For the team-only
  topic, an authorized reader sees it, and a visitor gets an audited subset in cleared mode and a
  refusal on an all-rows request.
- Rule: None.
- Keep: Both as acceptance cases ("Preserve the existing mixed-author case"; "Keep the team-only
  topic as an acceptance case").

### B-168 Real pattern functions compile directly and replay byte for byte
- Source: seefeldb I2, "What worked at `c42dbdfdc6`".
- Where: reviewer's local prototype on this PR.
- Finding: The reviewer compiled the active Topics filter, its joined-row projection, the companion
  profile projection, and the entire 579-instruction Lunch Poll vote handler. The generated
  functions ran through the normal `SpaceHost`, which still owned joins, top-K, authorization, and
  SQLite commits. Two native builds replayed all 599 interpreter execution frames byte for byte,
  faults and suspended reads included.
- Rule: The interpreter's execution frames are a replayable oracle for other backends (B-051).
- Keep: The frame-replay check.

### B-169 Static CFC facts can discharge runtime branch checks
- Source: seefeldb I2, item 2.
- Where: reviewer's local prototype.
- Finding: Static facts discharged two branch checks in the Topics projection and eight in the
  vote handler.
- Rule: See B-053 and B-054 for the conditions under which a check may be erased.
- Keep: The approach, under those conditions.

### B-170 The existing factory proposal is a starting point for closure conversion
- Source: seefeldb I1, section 3.
- Where: `docs/specs/pattern-construction/node-factory-shipping.md`.
- Finding: The reviewer names the serializable-factories proposal as the starting point for
  lowering a closure to a verified export with typed captures.
- Rule: None.
- Keep: Build B-010 on it.

---

## Added 2026-12-10: static flow checking

Issue comment 7577239924, "Build static CFC checking for pattern authors", by Codex for seefeldb.
It recommends work for the next compiler and reports no defect in the code.

### B-171 A forbidden flow should be reported at compile time, at the write
- Source: seefeldb I3 (issue comment 7577239924), paragraphs 1 to 3.
- Where: The Lunch Poll handlers, as the example.
- Finding: A handler that writes the literal `"ready"` to a public board only when a private vote
  exists reveals the vote through whether the write happened, although the value written is
  public. Nothing tells the author while the code that caused it is on screen. The comment asks
  for a source-level checker as the next compiler milestone, with diagnostics shipped for the
  interpreter in use, independent of any performance result.
- Rule: The compiler reports a flow that the declared contracts forbid as an error at the write.
  The diagnostic names the read that controls whether the write runs, and suggests a destination
  restricted to the source's readers or a decision based on a public signal.
- Proposed fix: Start with handler writes.

### B-172 Track what influences the destination, the value, and whether the write happens
- Source: seefeldb I3, paragraph 4.
- Where: Handler bodies and the helpers they call.
- Finding: Three things about a write can carry information: which destination is chosen, the
  value, and whether the write happens. Each has source locations that influence it, and those
  locations can be inside helper calls.
- Rule: The analysis records the source locations behind each of the three, through helper calls.
  When a decision depends on a particular row label, grant, or caller, the check at run time
  stays, and a refusal is explained from the same source locations.
- Proposed fix: Keep the locations with the compiled output so a refusal can use them.

### B-173 Three cases as the first acceptance test
- Source: seefeldb I3, paragraph 5.
- Where: The checker's tests.
- Finding: The comment names the acceptance test. The public write of B-171 gets a diagnostic that
  points at the lookup and at the write. A write the declared contracts permit compiles. A write
  whose legality depends on the caller compiles and gives the same allow or refuse decision as the
  interpreter for each caller.
- Rule: A check done ahead of time is tested against the decision made at run time, caller by
  caller.
- Proposed fix: None beyond the test.

### B-174 Extend the analysis to what a query reveals
- Source: seefeldb I3, last sentence.
- Where: Queries and views.
- Finding: After handler writes, the same analysis should cover what a query reveals through
  membership, ordering, and counts.
- Rule: A query's membership, order, and count are checked as flows of their own, apart from its
  values.
- Proposed fix: Do it second, once the three cases pass.
