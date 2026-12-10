---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Implementation decisions and first gate findings on the fork of Labs pull request 10481."
---

# Starting the compiled row runtime

## Fork and scope

The implementation branch started at
`15f6d2a3d9c8240a3927b3bd5fae56846543b8c8`, the GitHub head of
[pull request 10481](https://github.com/commonfabric/labs/pull/10481).
The cached `origin/pr-10481` pointed at `8d0f21038f`. Fetching the PR
explicitly matters when reproducing this work. The plan normally starts an
integration branch from main. The requested fork needs the proposal itself,
so this branch starts at the proposal. TGT-40 still requires a pinned main
revision for formal measurements of the current runtime.

The [combined implementation checkpoint](https://github.com/commonfabric/labs/pull/10499)
collects the branches listed below. The first deliverable was M0. Code and test authors used separate Sol
worktrees. The hardware probe uses disposable SQLite files. Production
storage, CFC decisions and deployments are outside this experiment.

## Decisions and evidence

1. **Time the transport on an established connection.** The existing harness
   can delay worker frames. The target specifies a socket between processes.
   The independent transport test upgrades a WebSocket to an echo server in
   another Deno process. It compares a proxied empty message with a direct
   one. An ordered burst and closure of the listener and open client test
   properties that a delay applied to a stopwatch would miss.
2. **Distinguish two cold starts.** The serving loop can release a space,
   while the memory server retains its opened engine. The integration
   fixture seeds a new space through its normal creation path. The first
   version restarted an in-process server object. An independent review
   caught that both client and server still shared the same OS process.
   The revised fixture waits for the seed process to exit, starts a new Deno
   process over the same store, and checks its engine registry and open
   SQLite descriptors before connecting a viewer. The ACL scenario verifies
   deny, grant, and revocation. macOS descriptor inspection was exercised
   against a deliberately open WAL file. Linux uses the process's descriptor
   directory. A review found that other platforms could return no descriptor
   evidence and still start the timer. The fixture now refuses the run if
   the host cannot inspect descriptors. Production parking after a pattern has run remains a separate
   TGT-33 prerequisite. The fixture rejects synchronous termination so its
   caller can await disposal of the proxy, child, and scratch directory.
3. **Distinguish persistence from durable acknowledgement.** Opening a
   temporary file with the current memory engine and querying its connection
   returned `journal_mode=wal`, `synchronous=1` (NORMAL), and `fullfsync=0`.
   The ordinary commit calls `runAtomicCommit` without the option that
   temporarily sets FULL. A file survives a clean close in either mode.
   Treat the ordinary path as ineligible for a stable-media comparison.
   Changing its settings globally would alter the product being measured.
4. **Qualify the device independently.** M0.6 names no machine. The available
   Mac is a candidate for development runs. The probe checks the requested
   SQLite settings and reads acknowledged markers. A second connection and
   an orderly restart leave the device's behavior on power loss unknown.
   A device-level trace with a documented storage guarantee or supervised
   power loss on a designated machine is the remaining evidence. See the
   [qualification procedure](../../development/compiled-row-reference-hardware.md).
5. **Assign tests to actual work packages.** The verification catalog contains
   265 test definitions. The plan relied on implementers inferring ownership
   from the passages they read. Under the check of Goal and Tests fields and
   the explicit fallback table, 156 had no assignment. The coordinator
   assigned them to the packages that first exercise the behavior and named
   the later package when the full path comes later. For example, M0.6 owns
   reference storage qualification and M2.1 reruns it on the binding.
   Removing T-TGT-5's owner makes the checker fail even though the identifier
   still occurs elsewhere in the plan. Ownership records a future obligation. The explicit deferred case is T-CORE-14,
   which only applies if a later change introduces a compiled function.
6. **Keep the byte ceiling provisional.** CORE-17 asks for a ceiling derived
   from the first-screen budget before any engine exists. A latency target
   and an RTT alone cannot determine a byte count. The workspace records
   the assumed throughput and competing first-screen bytes alongside the
   proposed limit. CORE-17 originally required agreement before the first
   crate, whereas M0.4 requires an empty crate to test that check. The fork
   permits the empty toolchain fixture and keeps the measured Home and room
   payloads and approval ahead of engine code.
7. **Measure the browser's route.** The development shell can be served
   through a proxy and still obtain a direct memory address from deployment
   metadata. A pilot timed like that would include the wrong network path.
   The next setup advertised the listener through `MEMORY_PUBLIC_URL`. The
   browser runner verifies the memory WebSocket route for each viewer.
   Untimed setup uses the poll's own option-creation handler. Cast and recast
   begin at the trusted browser click. The observed endpoint is the rendered
   winner plus the matching vote tally. A confirmed layout is the extent of
   the display evidence.
8. **Give each scenario its own initial state.** TGT-15 required a parked
   start for every control. Module 01's shared-edit target requires three
   viewers already seeing the selection, and a new Home has no existing rows
   to park. The fork applies the parked-start requirement to cold opens and
   measures shared edits in open views. Ten voters and ten options define
   the poll population. Three browsers remain to observe each gesture. The
   server's 100-event burst has a different concurrency requirement and
   endpoint from this single-gesture control.
9. **Keep diagnostic samples out of the results table.** The two-hop probe
   uses the real graph query, checks all 2,001 returned snapshots, and checks
   that the query retains no evaluation cache. It holds the result fixed
   while varying earlier selected-leaf revisions and off-selection rows.
   Space admission is checked by an outsider refusal. The graph call itself
   does not include recipient-specific filtering. The CFC probe instead
   holds 800 read activities and 200 write attempts fixed as stored history
   grows. These reads repeat 200 paths, the writes target paths in one
   document, and the fixture supplies link-write policy metadata. It ends
   at the prepared verdict. Each program emits its endpoint, raw samples,
   absent counters, and machine-readable ineligibility for comparison.
   A direct storage fixture has no pattern-handler seed events. The server
   [inventory](../../../runtime/memory/bench/compiled-row-controls/README.md)
   distinguishes remaining runnable counterparts from operations that the
   current runtime does not expose.
10. **Keep independent changes reviewable.** Each package targets the
    experimental integration fork. The ordinary Deno CI workflow targets
    pull requests to main. The new Rust workflow ran on the integration PR
    because it filters on paths. Keeping its trigger separate let that PR
    verify the actual shipped toolchain without scheduling the main branch's
    matrix. Local Deno gates still ran. The empty crate has zero behavior
    tests, so the reviewer injected a failing Rust test into a temporary
    copy and observed the WebAssembly test command fail. Other negative
    controls included a Clippy warning, bad formatting, and an oversized
    gzip artifact.

11. **Keep native failure containment.** A Rust review found that the first
    release profile made a panic abort the whole native server. Removing that
    override kept native unwinding and the WebAssembly trap. A release
    executable caught a deliberate panic and continued. A deliberate failing
    WebAssembly test exited unsuccessfully. Negative catalog checks now
    reject a malformed list and a missing or unknown owner even when a note
    names a real package. The reviewed assignments distinguish the durable
    receipt from client evidence and place generic measurement counters
    with the results writer.
12. **Compare each existing browser fixture with the actual endpoint.** A
    separate Sol run used the file-backed, ACL-enforcing server and ran four
    tests successfully (five steps). The first-Home fixture creates the
    profile before navigating to Home. Home reload checks profile durability
    and reuses the page. The FabriChat fixture exercises three real browsers
    and message rendering but lacks the parked open, the 30/120 data shape,
    and the joint message, badge, and composer endpoint. The Topics test
    checks ordered 50-card pages over 55 topics. It omits the private
    backlink and concurrent creates. The board-scale fixture omits citations
    and skips larger sizes by default. None of these supplied the missing
    matched control by simply timing the existing test.
13. **Use the actual policy boundary in the language survey.** Lunch Poll's
    host can clear another person's vote when removing an option or resetting
    the poll. LANG-15 reserves modification of a statement for its issuer.
    Deleting the referenced row also leaves the statement in existence under
    DATA-54. A host-supplied identity, caller-controlled authorization flag,
    or hand-built compound key would give the wrong answer. The survey
    documents the missing operation and its real source in each pattern's
    NEEDS file. FabriChat's space-role check at commit and its profile-based
    display policy are distinct. Home has private host provisioning and
    inbox adoption evidence. Topics uses opaque numbered references and an
    ordering tie-break on a member link. A projection that ordinary
    TypeScript accepts establishes only the expressible part of each survey.

14. **Distinguish language declarations from executable references.** The
    workspace package exposes typed field, identity, policy and scope
    constructs. Search uses executable reference implementations with
    Unicode 17.0.0 tables, a software logarithm and fixed-order vector
    sums. The package test imports search through its public entry and
    covers Unicode spans, score ordering, single-precision rounding and
    invalid vector components. The tokenizer oracle agreed on an astral
    letter, a combining mark and a length-changing fold. Review also
    caught a TypeScript limitation: specifying only the input type
    parameter defaults the result to `object`. The package documents
    annotating both type parameters or inferring both from the function.
    The survey composes the room and message row with the output preserved.
    The package declares embedding requests. It does not call an embedding
    service during type-checking. Another review showed that an ordinary row
    with a required field named `issuer` could omit it on insertion. The
    fix applies the implicit issuer only to a `Statement`; type tests
    exercise both push and insert-before. The four survey imports
    and the package tests passed again with that fix.
15. **Keep package history in the combined checkpoint.** Each integrated
    package commit is an ancestor of the implementation branch. The browser
    package stacks on the transport package, and the survey consumes the
    authoring package by name. This preserves the actual SHAs tested on
    those branches, including fixes made in response to review.

16. **Record only defined operation results.** The L.6 generator produced
    787 vectors in 13 families. Both generation runs produced identical
    file contents. Changing one expected output made verification fail.
    Encoding floating-point bits explicitly preserves negative zero and
    canonical NaN. Unpaired surrogates use UTF-16 code units. Search
    vectors use the L.2 reference and preserve its highlight offsets.
    Arbitrary-input math functions awaiting a pinned implementation,
    grapheme segmentation, date arithmetic, typed JSON validation and
    durable collection semantics remain open. The two Rust targets still
    need an operation library before they can run these cases.

## Reproducible observations

Both Lunch Poll runs seeded ten options and ten voters, opened three
independently authenticated browsers, and observed the rendered winner and
tally switch from Place 1 to Place 2. The first run observed all three
viewers converge 1,252.5 ms after the cast and 362.4 ms after the recast.
The coordinator's repeat observed 1,097.6 ms and 676.5 ms. Each figure is
one gesture. The runner withheld percentiles. Both runs used the same
history size and lacked a stable-media endpoint. The [browser procedure](../../../patterns/integration/m0-lunch-poll.md)
includes the deployment address that each browser must actually use.

On the M5 Max development machine, the FULL-sync qualification probe read
back 300 markers. The median transaction took 3.78 ms and the 95th
percentile took 4.16 ms. The probe reported stable media as unverified.
The graph and prepare probes returned their expected values at 100, 1,000
and 10,000 history rows. Each emitted one diagnostic sample at each size.
Neither proved matched recipient authorization or durable commit.

## Work-package reviews

- [M0.1 transport and file-backed startup](https://github.com/commonfabric/labs/pull/10491)
- [M0.2 Lunch Poll browser endpoints](https://github.com/commonfabric/labs/pull/10493), stacked on M0.1
- [M0.3 server controls and inventory](https://github.com/commonfabric/labs/pull/10492)
- [M0.4 Rust and verification catalog](https://github.com/commonfabric/labs/pull/10487)
- [M0.6 hardware qualification](https://github.com/commonfabric/labs/pull/10489)
- [L.1 survey sources and per-pattern gaps](https://github.com/commonfabric/labs/pull/10497)
- [L.2 authoring declarations and search references](https://github.com/commonfabric/labs/pull/10495)
- [L.6 operation vectors](https://github.com/commonfabric/labs/pull/10500)

## Integrated checks

On the combined M0 and language branches, repository formatting, lint,
workspace type checking, all 22 additional repository gates, and the 674
checked documentation blocks passed. The ten-minute test-gap selector ran
11 additional units and reported 46 passing cases. Its budget left 5,285
units out and this host excluded one reload unit. Native and WebAssembly
builds, Clippy, the empty test harnesses, the 265-entry catalog and the
compressed-size check passed. The language package passed its five search
test steps and all four survey files type-checked. The coordinator also
regenerated every vector from a clean directory, compared it byte-for-byte,
and verified that corrupting the search file made the check fail.

## Gate disposition

M0 remains open. M0.5 needs matched controls. M0.7 depends on a qualified
reference server. M0.8 needs both before it can produce the single table of
controls and floors. No official latency, speedup, or Gate A comparison is
recorded here. M1 engine development awaits the M0 gate.
