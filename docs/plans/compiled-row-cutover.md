# Compiled-row cutover

**Hold the merge for the owner.** The compiled-row CLI defaults to
Watershed. Keep general writes closed during the Topics transfer and
verify the destination before reopening them.

[Implementation PR #10529](https://github.com/commonfabric/labs/pull/10529)
lands the runtime and the [specification](../specs/compiled-row-runtime/README.md)
together on `main`. The owner makes the final merge. Update this checklist
when a gate changes and record the revision for each new measurement.

## Launch status

Checkpoint on December 19, 2026 at `c65696e5df` on `compiled-row/v2`.
Checks on this revision do not cover follow-up patches.

- [x] Integrate the shared space engine, unified profiles, links, `once()`,
      `agent()`, the Rust harness and the browser client. Keep the Deno
      FUSE mount. Keep `patterns-legacy/` outside live pattern checks.
      The [iframe bundle gate](../../tasks/test-topology/gates.ts) covers
      two examples and six showcases.
- [ ] Verify the 50 ms warm FabriChat send target on Watershed. Check
      the new message in the visible timeline. In the 100-message room at
      `69c97ce59e`, the sent text reached the DOM outside the viewport.
      The next animation frame alone cannot establish visible delivery.
      [Window reuse measurements](../history/development/performance/2026-12-20-chat-window-reuse.md)
      isolate the traffic savings. Profile the remaining server time
      before delivery and check that the composer leaves the new row visible.
      Keep both durability barriers in the harness. The 100-session
      [AGENT-46](../specs/compiled-row-runtime/29-harness-targets-and-conformance.md)
      target is 12 ms median and 20 ms p95.
- [x] Deploy Watershed, verify discovery and exercise a private counter
      through the CLI and Chrome with the same key. Watershed allows 1,000
      owned spaces by default under [infra #5266](https://github.com/commonfabric/infra/pull/5266).
      Other deployments keep their own limits.
- [x] Allocate the [permanent Topics board](../../tasks/topics/board.ts)
      and verify public write permission. The destination was empty at
      verification. Preserve its address, signer and deployment identity.
- [x] Complete the review pass on #10529. At `1d978b870d` all 115 threads
      were resolved and 29 checks passed with two skipped.
- [ ] Recheck the final candidate for new threads and failing checks.
      Require zero unresolved threads before merging #10529.
- [ ] Verify [chat extension publication](../../base/pattern-language/survey/chat-extensions/NEEDS.md#session-drafts-and-publication)
      through the signed server. Refuse any private-to-shared write
      without an approved release. The text entered for publication in
      OfferHelp and Quote uses the space policy and session scope (DATA-67).
      Note drafts and selections use the Note's reader policy. Keep personal
      search and hide state private. Check Note editor delivery, the
      unavailable message for a nonreader and atomic reaction publication
      with a captured verb (CORE-102).
- [ ] Check cold startup separately from warm sends. At `1d978b870d`
      [CI](https://github.com/commonfabric/labs/actions/runs/50555586151/job/155996311848)
      measured first WASM entry, first reply and interactivity from the
      first byte. Lunch Poll took 148, 208 and 210 ms. Topics took 160,
      200 and 212 ms. The CI startup limit is 750 ms and the local limit
      is 150 ms.
      A single sample cannot establish CLIENT-61's proposed 150 ms p95.
      Report the 250,000-byte compressed WASM and 470,000-byte combined
      budgets even when the size checks only warn. Track CORE-17 until the
      bundle fits or the specification records an exception. For WebAssembly
      it records one: a build may have up to 1,048,576 gzip bytes. It records
      none for the combined budget.
- [ ] Refresh against `main`, verify the scope of any `base/ci/` changes,
      run the repository and Rust gates, and check all workflows on the
      candidate commit. Verify the published revision on Watershed, repeat
      the smoke test and check CFS against that Labs revision, including
      `runtime/client` imports, profile lookup, delegated devices and Loom
      panels. Keep the pattern evaluation curriculum running against it.

## Topics transfer

Only Topics is in scope before the merge. The authorized transfer uses
a fresh export after the Estuary freeze. At `07c3924df8`, all import batches
have committed. Verify each discussion and the final grants before opening
the destination.

1. Check destination identity, contents and permissions again. Stop on any
   unexpected rows. Take a restorable backup, save the complete Estuary
   access list and verify the operator can restore it. Prevent concurrent
   destination writes during import.
2. Once authorized, freeze Estuary writes, verify the freeze and take a
   fresh export. Record a manifest including removed entries, authors,
   timestamps, topic numbers, replies, links and mentions. Keep dumps,
   signing material and access lists outside the repository.
3. Import in source order. Split long text at safe boundaries within the
   95,000 UTF-16 unit limit and batch at most eight mentions. On resume,
   reconcile committed source IDs before retrying any batch.
4. Compare the complete manifest and reconstructed text. Check for gaps
   and duplicates and read representative threads through the Topics CLI.
   Rehearsal counts for comparison only were 4,732 topics, 15,272 comments
   (five removed), 4,269 links (25 removed) and 2,323 mentions.
5. On failure, stop importing, isolate the partial destination, restore and
   verify the original Estuary access list and reconcile before retrying.
   On success, verify the public writer grant on Watershed and read-only
   access on Estuary. Keep a single writable source of truth.
6. Report the revision, checks, reviews, deployment, transfer reconciliation
   and rollback readiness to the owner. Wait for the owner to merge.
   Announce the move only after verification.

## First work after the merge

- [ ] Close [#10481](https://github.com/commonfabric/labs/pull/10481)
      once its changes are on `main`. Retarget the open children
      [#10531](https://github.com/commonfabric/labs/pull/10531) and
      [#10570](https://github.com/commonfabric/labs/pull/10570) to `main`
      and review their resulting diffs.
- [ ] Before growing the store, settle the first three format questions
      below. Rehearse an upgrade of a populated Home space through the
      `chatProfiles` to `personas` change (PLAN-11). Watershed starts
      from fresh state. Its successful startup gives no evidence that
      existing spaces upgrade safely.
- [ ] For each remaining space, inventory owners, grants, links and
      schemas. Restore a backup in isolation, rehearse the migration,
      compare data and permissions and test rollback before scheduling
      its switch. Keep the source available until acceptance.
- [ ] Retire automatic pattern-index sync at cutover. Manual sharing in
      [#10639](https://github.com/commonfabric/labs/pull/10639) covers
      individual shares. Follow the [compiled publisher plan](compiled-row-index-publishing.md)
      before enabling automatic publication again.

### Value model and stored data

Track all nine review topics from [the spec review](https://github.com/commonfabric/labs/pull/10481).
The first three affect stored data and identifiers. Require migration
fixtures and agreement across Rust, the browser and the authoring tools.

1. [ ] Distinguish instants, calendar days and both duration units
       (LANG-100). Check decoding and define how to migrate unitless numbers.
2. [ ] Implement [DATA-7](../specs/compiled-row-runtime/05-data-model.md#values-and-absence)
       and LANG-96. Store `null` as a present value. Preserve absent fields
       on upgrade. Check optional and nullable declarations independently
       through compilation, the wire, SQLite, identity keys and replay.
       Include the lazy fallback in the compiled tests.
   - [x] Preserve missing optional fields when promoting packed values
         to indexed columns. The scan and window checks in item 8
         distinguish missing fields from present values after restart.
3. [ ] Specify extensible value encoding and content identity, including
       policy digests (PLAN-56, STORE-76). Share vectors.
   - [x] Preserve retained plan and blob addresses across a format 4
         upgrade. Rewind a deletion and compare the restored values
         ([#10675](https://github.com/commonfabric/labs/pull/10675)).
   - [x] Decode each retained executable and verify its stored hash
         before migrating formats 3, 4 and 5. Check that an unsupported
         plan format or a mismatched hash leaves the schema, format,
         vacuum setting and journal mode unchanged. Check the same
         identities when reading retained plans and declarations. The
         [sequencer tests](https://github.com/commonfabric/labs/blob/e20b5c452a24ee46fc558eb7de8e8d83bbaa4fc2/runtime/core/store/tests/sequencer.rs)
         passed at `e20b5c452a` in [#10679](https://github.com/commonfabric/labs/pull/10679).
   - [x] Verify stored plan identities in source history and follow
         publication (PLAN-58). At [`50364fe2eb`](https://github.com/commonfabric/labs/commit/50364fe2eb5f2c1531fbc77af9257d4a1ac42131),
         the store tests reject mismatched frames during history reads,
         reconstruction and release of a root or child plan. Restoring
         the original bytes lets the same operations succeed.
   - [x] Refuse to reuse a plan hash for different executable bytes
         during installation or replay. At [`fca45a1434`](https://github.com/commonfabric/labs/commit/fca45a143412dd2b5120fd21ff082d9494428cc0),
         the sequencer test checks that a conflict leaves the destination
         rows and log unchanged. Reinstalling and replaying identical
         bytes preserve the destination's source bundle.
   - [x] Check that each applied handler event in retained history
         names a plan in the source catalog before upgrading formats
         3, 4 or 5 (STORE-71). At [`17c99ac8b7`](https://github.com/commonfabric/labs/commit/17c99ac8b731706c89914697ef70314fa7f448a8),
         the store tests reject a missing historical plan and replay
         two plan revisions, refusals, space transactions and source
         installs after a format 5 upgrade.
   - [x] Preserve direct undo, recovery and branch policy records
         without a handler plan. The [history test](https://github.com/commonfabric/labs/blob/67b3a3faf47ebd41d13d46d6828a84b5e7da7dc3/runtime/core/store/tests/history.rs)
         compares all three records before and after the upgrade.
   - [ ] Support replay of those direct operations in the sequencer
         without looking up a handler for the zero hash.
   - [x] Validate executable frames embedded in retained source
         installations before upgrading. At [`0bb425a6fc`](https://github.com/commonfabric/labs/commit/0bb425a6fc4deae10a8a4cd939565dfe2433903e),
         the store tests reject an unsupported import or root, a
         mismatched root hash and a damaged evidence blob. Restoring
         the original bytes lets the upgrade succeed.
   - [x] Check that the verifier supports the execution profiles of
         retained applied handler events and embedded source plans
         (PLAN-13, STORE-71). At [`07911c0a07`](https://github.com/commonfabric/labs/commit/07911c0a0735cb28c355d69d3bb7e90f24a6fc2d),
         the upgrade tests reject unavailable profiles on handler plans,
         source roots and imports. Trimming the last event that needs
         the unavailable profile lets the upgrade proceed.
4. [ ] Reconcile compound keys in the [key comparison](../specs/compiled-row-runtime/05-data-model.md#value-equality-and-keys)
       with the operation library's scalar input restriction. Replay the Map
       and Set vectors in native and WebAssembly builds.
5. [x] Compare compiled values with a JavaScript engine's (LANG-5). The
       [comparison](../../base/pattern-language/test/README.md) runs the
       language fixtures and generated programs in both.
6. [x] Round-trip the following values through the native client (CONN-2).
   - [x] Preserve nonfinite numbers and signed zero in [client JSON](../development/cf.md#read-and-call).
         At [`cc296e1155`](https://github.com/commonfabric/labs/commit/cc296e115557fe06a39cac89a4a53f62521bc0cf),
         the client tests compare event and query bytes with typed
         arguments and round-trip nested bindings. The CLI writes all
         four special numbers and reads them back after a server restart.
   - [x] Preserve text containing unpaired UTF-16 surrogates in typed
         reads, JSON and input bindings (CORE-79). At [`f53dce1c4c`](https://github.com/commonfabric/labs/commit/f53dce1c4c4dda2e884c19f9ad52e0f84e04dc62),
         the CLI distinguishes unpaired surrogates from replacement
         characters after a server restart. Rust callers matching
         `TypedValue` exhaustively need to handle `Utf16`.
   - [x] Check large integers, bytes and row references. At [`9bdd8a6ee3`](https://github.com/commonfabric/labs/commit/9bdd8a6ee34d7d3373ac277886654150469a70e8),
         the client decodes binary receipts, checks typed conversion
         and passes serialized JSON results back as verb arguments.
         The event bytes match for signed 64-bit limits, integers just
         outside the JavaScript safe range, empty and nonempty bytes
         and both forms of same-space row reference.
7. [ ] Complete the value inventory in module 05 with per-type encodings,
       limits and handling of unknown types.
8. [x] Compare all nine orderable field types across store scans, indexes
       and windows (CORE-91). At [`346b32e177`](https://github.com/commonfabric/labs/commit/346b32e17725e9a8b5b6ec43bdea92789472ba18),
       the store tests promote packed fields, reopen SQLite and compare
       full rows from SQLite and in-memory windows against a scan.
       Both sort directions put missing fields last and break ties by
       ascending row ID. The checks cover a limit inside a tie and
       lookups by value and by absence.
9. [ ] Specify mixed sends, verb failure details and result checking for
       `once<Result>` across patterns (CORE-102, LANG-136).

### Security, parity and performance

- [x] Use existing SQLite indexes for eligible filters that compare a
      referenced numeric field with a parameter. Verify instance ownership,
      visibility on nonmatches, duplicate keys, ordering and the remaining
      predicate before applying the window. Check the result against full
      evaluation with an independent inventory pattern.
- [x] Verify the [benchmark entry point](../development/BENCHMARKS.md)
      against the deployed Topics board. Exercise two populated discussions
      in the Activity window and verify the visible replies on return.
- [ ] Bring sidebar selection on the installed Topics board to at most
      100 ms on loopback, ideally 50 ms. Time the click through the first
      visible frame with the selected heading and replies. Report the
      first selection, repeated switches and switches after at least a
      second of inactivity separately. Model network round trips and
      transfer time separately from the loopback result.
  - [x] Check installed window reads with interleaved rows.
  - [x] Keep large, active projections within a shared memory budget and
        check authorization on every lookup across clock changes.
  - [x] Measure first selection and repeated work on unchanged lists
        against a disposable instance with matching discussion sizes.
  - [ ] Recheck the full board after rollout. Track the 50 ms goal and
        repeat the loopback measurement under load.

- [ ] Replace the [temporary self-declaration policy](../development/EXPERIMENTAL_OPTIONS.md#trusted-action-endorsement)
      when the server can enforce the agreed trust policy for installed
      plans and their successors. Strict mode checks exact plan hashes and
      explicit bindings. Track succession under LABEL-97 separately.
      Check a confirmed FabriChat send and
      reload on Watershed without a per-build configuration change.
- [ ] Specify explicit declassification through a trusted action with
      self-certification initially. Bind the reviewed value, source version,
      issuer, session and destination audience to one gesture. Refuse replay
      or a changed value or audience. Require the CFC specification and
      proof before implementation. Gesture endorsement alone grants no
      release of personal data. LABEL-94 covers pattern references.

- [ ] Finish [#10614](https://github.com/commonfabric/labs/pull/10614)
      and topic 4583. Audit component events outside the reviewed list,
      test initial toggle state for leaks and derive argument labels on the
      server independently of browser claims.
- [ ] Reconcile CFC coverage against the [conformance statement](../specs/compiled-row-runtime/conformance-statement.md).
      Check exchange rules and witnesses, confidentiality atoms, disclosure
      and prompt influence, mailbox and record labels, sub-agent dialog
      ceilings, protected writes and the eleven browser suites. Record an
      equivalent test or an explicit gap for each.
- [ ] Resolve pending rulings in batches. Run `deno task check-ruling-markers`
      and review the decisions alongside the tests. The checkpoint has 235
      sites across 70 requirements. Include successor trust and follow
      policy before enabling new defaults.
- [ ] Verify Rust harness parity for browsing release rules, signed-in
      reads and job-started runs (#10528, #10554, #10569). Check the Home
      activity key and defaults (#10507) and the Message@1 tag reservation
      (#10572). Evaluate sign-in and recovery beyond key files and device
      linking.
- [x] Report live Rust and SQLite allocation deltas separately from
      space arena and process RSS growth. See the
      [T-TGT-15 viewer memory record](../history/development/performance/2026-12-20-viewer-memory.md)
      for the initial test configuration and measurements. Gate the space
      arena, live Rust allocations and live SQLite bytes when available
      separately at 64 KiB per additional class. Report RSS separately.
- [x] Fetch the verified deployment description alongside the shell
      module. Start the worker and WebAssembly downloads during sign-in.
- [x] Issue 30-day browser device grants and 30-day profile read grants. Send the identity-signed grant,
      signed personal space creation request and device proof together.
      Reuse the accepted lease for the shell.
- [x] Route shell reads and rendered subscriptions through one engine
      session per active identity. Share request, subscription and signing
      sequences. Route replies to the issuing view and distinguish exported
      verbs from mounted handlers when their numbers coincide. Keep other
      views live when one closes and route outstanding receipts to the
      journal. Independent embedded hosts own their own recovery journals
      and connections.
- [x] Include the initial pattern address in the engine session proof when
      the deployment offers `first-view`. Load Home and personas separately
      from the first pattern. Keep the explicit directory requests for
      sessions without an opening view.
- [ ] Replace the shared directory frame tick with per-batch scheduling
      for combined releases under
      [LABEL-54](../specs/compiled-row-runtime/08-labels-and-policy.md).
      Change the two-gesture case in
      [`a_directory_release_with_multiple_batches_waits_in_either_order`](../../runtime/core/server/src/queue/worker.rs)
      to expect immediate delivery to UI viewers. For a gesture and a
      background batch with disjoint viewers, delay only the background
      update. Test both arrival orders and overlapping subscriptions.
      Preserve queue order and atomic delivery of each commit.
- [ ] Bound retained directory deliveries once all active readers have
      advanced past their replies. Exercise a reconnect with simultaneous
      pending actions in several inline views.
- [x] Resolve external handles in batches within one snapshot. Reuse
      verified external values from collection scans in the bounded image
      cache. Evict cached values before refusing required allocations.
- [x] Measure the first subscription to a cold space. Count rows hydrated
      separately from SQLite results. Compare the opening view and the
      first interaction after deferring inactive collections. Follow the
      [browser measurement procedure](../development/BENCHMARKS.md).
- [ ] Reduce repeated row reads during window changes. Measure duplicate
      fetches within a snapshot and across consecutive selections. Preserve
      the authorization, expiry and reference checks for every use.
- [ ] Rerun the [mail workload](../../runtime/core/workloads/mail/README.md)
      on Watershed at 215,000 and one million messages. At one million,
      improve bulk writes from 120 toward 400 rows/s and restart reads
      from 42.7 and 45.1 ms toward 15 ms. Compare indexed reads, search
      and writes with same-run SQLite measurements. Measure server handoff
      p95 directly against 10 ms. The 29.54 ms client receipt includes
      transport.
- [ ] Measure Rust cache reuse, test scheduling and binary builds across
      browser tests. Compare cold and warm CI wall time on the same test
      selection and verify that each browser still gets isolated state.
