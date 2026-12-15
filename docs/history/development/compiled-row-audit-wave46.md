---
status: historical
created: 2026-12-13
archived: 2026-12-14
reason: "Wave 46 audit snapshot of compiled row runtime cutover readiness."
---

# Compiled row runtime v2 · Wave 46 cutover audit

## 1. Executive verdict

**Hold M12. Readiness 3/10.** A new space can resolve a root that its own socket
cannot open. The effect dispatcher and remote peer library have working test
callers but lack the corresponding production connections. Passing the
conformance suite currently requires three operations to remain pending.

I give one point for each demonstrated capability. Local compilation, configured
space reads and calls, and receipt recovery earn three. The seven outstanding
checks are opening a newly created root, completing sharing and administration,
running the required effects, running required remote reads, passing the full
surface matrix, meeting the release budgets and repository gates, and rehearsing
accepted rewrites against copies. Effects and remote reads depend on the carry
list (`docs/plans/compiled-row-runtime/m12-cutover.md:11–13,37–52`).

**Scope.** Source at `8318541e507c` on `crr2/w46-full-audit-review`, compared
with the local `origin/main` merge base `67f6d053c613` (1,163 changed files). I
read the integration paths below, sampled tests and reviewed parallel read-only
traces of the host, durability and timing paths. I ran local checks and release
tests. I did not certify every merge, deploy a service, or include unmerged
sibling work. The checkout has specification modules 00–16. Contract citations
use the local contracts ref
`origin/claude/compiled-row-runtime-cutover-contracts-a2d372` at `8fb0510d0e50`
(denoted **C**), read with `git show`. This distinction matters for both the
proposed settings and SHARE-6.

**Assurance limit.** This report covers engineering readiness, documented
requirements, gate coverage and test evidence. It excludes adversarial
vulnerability discovery, exploit development and independent security
certification. Identity, authorization, evidence, privacy and label-flow
guarantees remain unverified beyond the specific observations below. A green
check or an absent search hit cannot establish those guarantees.

## 2. Findings and decisions

P0 blocks the indicated cutover path. P1 requires correction or explicit
disposition before sign-off. P2 improves maintainability or evidence quality.
“Trace” means the cited code establishes the control flow. “Run” means a local
command reproduced the result. A risk is explicitly labeled. Paths beginning
with a crate name are relative to `runtime/core/`. In plan and spec citations
the common directory is `docs/plans/compiled-row-runtime/` or
`docs/specs/compiled-row-runtime/` respectively.

| Priority and requirement                              | Evidence and impact                                                                                                                                                                                                                                                                                                                                                                                                                                               | Minimal change and acceptance test                                                                                                                                                                                                                                                |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P0 · C.8b → C.6, READ-2, ADDR-9                       | Trace. `server/tests/spaces_directory.rs:1084–1106` subscribes to the space instance and resolves a **different** root ID, then stops. `server/src/session/socket.rs:625–643` returns after directory dispatch. `server/src/directory/routing.rs:193–197,280,319–325` matches describe, subscribe and event only for the space instance. A resolved application root cannot supply the first frame there.                                                         | Route other installed instances to the space's execution worker under the same writer. Extend that test to describe the returned entity, subscribe, call a verb, check the delta and repeat after restart.                                                                        |
| P0 · C.10–11 → C.15/17, SPACE-17, SHARE-9, LIFE-63–72 | Trace. Directory enumeration filters to grant, revoke, leave and delete (`server/src/directory/views.rs:112–118`). The corresponding codec stops at those four (`abi/src/space.rs:278–315`). Review handling still returns a handler result for invite/recover (`server/src/directory/review.rs:63–103`). C.11b is outside this snapshot.                                                                                                                         | Carry the executor's full typed operation set through discovery, arguments, dispatch and receipts. Require live invite, preview, redeem, save and recover with a restart before crediting C.11b.                                                                                  |
| P0 · M9 if used, EFFECT-8/11/12                       | Trace. `compiler/src/lower/derived.rs:183–196` emits a demand handler. `exec/src/runtime/machine/operations.rs:109–112` emits an enqueue. If that reaches the browser server, `server/src/exec_core.rs:876–896` sends it to `server/src/exec_core/dispatch.rs:29–53`, whose fallback is “Unsupported effect destination”. The scheduler selects schedule triggers (`server/src/runtime/browser.rs:99–100`). Dispatcher opens are confined to tests and workloads. | Register demand activation and pass enqueues through the checked outbox in the writer's event transaction. Recover the dispatcher on wake and drain completions through the same writer. Require one client call, process interruption and one settled result at a counting sink. |
| P0 · M10 if used, C.14, T-XSPACE-12                   | Trace. Searching Rust for `Peer::open` and `.fanout(` finds callers only in `server/tests/two_servers.rs:661,987,1160`. The remote handler is supplied by the test at lines 387–420 and 668–675. Real TCP between test processes does not establish a route between deployed binaries.                                                                                                                                                                            | Connect the server's remote stage scheduler to the peer client and dispatch incoming work to hosted spaces. Repeat the read and reconnect checks with two stock binaries.                                                                                                         |
| P0 · M11.1/4/7, LIFE-36/38                            | Run and trace. Six entries and 18 plans compile. `patterns-row/README.md:20–37` still lists UTC versus local day, split Topics entries and separate Home protocols. `m11-lifecycle-and-rewrite.md:37–45,121–137,175–198,220–230` requires original assertions and a transition report.                                                                                                                                                                            | Land the parity harness and transition tool, run the originals for each carried rewrite and obtain an owner disposition for every difference on copies.                                                                                                                           |
| P1 · C.18, VERIFY-18                                  | Trace. `runtime/row-client/conformance/matrix.ts:708–714` always appends three pending rows. `runtime/row-client/conformance/runner.ts:41` fails only on failure. `runtime/row-client/conformance/conformance.test.ts:207–227` expects precisely that incomplete result. Even an implemented create operation cannot turn the row green.                                                                                                                          | Run creation against a creation-enabled deployment, replace the two other placeholders with live checks, and fail release mode on any pending or absent required surface.                                                                                                         |
| P1 · M6.4/5, C.8b                                     | Trace and scaling risk. `server/src/directory/create.rs:51–58,136–192` opens and retains each live store. `server/src/session/socket.rs:631–642` holds a directory mutex through dispatch, including receipt publication (`server/src/directory/receipts.rs:144–158`, `server/src/directory/create.rs:93–100`). Idle file use and interference in this mode remain unmeasured.                                                                                    | Keep registry lookup short, park idle spaces and serialize disk work per space. Repeat idle file counts and hot-neighbor latency tests in creation mode.                                                                                                                          |
| P1 · C.17, SHARE-14/18                                | Trace. `base/pattern-language/fidelity/home-protocols/README.md:62–74` documents a fixture that applies the role view itself. `server/src/describe/mod.rs:332–357` starts compiled verbs at writer. The fixture's sender offer cannot run through this deployment.                                                                                                                                                                                                | Bind the plan's declared verb role through generic description and admission. Test offer delivery on the deployed path with the recipient disconnected.                                                                                                                           |
| P1 · C.17, SHARE-18                                   | Verified ID reuse, conditional stale-receipt risk. `base/pattern-language/fidelity/home-protocols/protocols.ts:105–113` hashes the same space and step for every leave. `base/pattern-language/fidelity/home-protocols/README.md:48–52` requires a new ID after rejoin while receipts apply. `base/pattern-language/fidelity/home-protocols/protocols.test.ts:300–304` repeats one leave.                                                                         | Specify a durable membership occurrence as part of the step key, identical across retries and devices. Test join, leave, rejoin and leave with lost replies in both cycles. Reconcile the recipe with SHARE-18 first.                                                             |
| P1 · M0.8, D19                                        | Trace. `m0-controls-and-floors.md:259–272` requires marker validation. The repository search found no implementation referencing this marker family. `tasks/check-cfc-correspondence.ts:776–793` budgets a different marker family.                                                                                                                                                                                                                               | Add the required inventory check against a pinned ruling list and a built-requirement manifest. Test malformed, unknown, ruled, missing and multi-marker cases. Require a decision or recorded acceptance per open row.                                                           |
| P1 · M12.5 package checks                             | Run. Nine upward imports in `base/pattern-language/fidelity/fabrichat/browser.ts:8–15` and `base/pattern-language/fidelity/profile/smoke.ts:9–12` also close the compiler/language/client cycle.                                                                                                                                                                                                                                                                  | Move both browser drivers to row-client integration and keep reusable workload inputs in base. Rerun both graph checks.                                                                                                                                                           |
| P1 · PLAN-5, T-LANG-20                                | Run. `base/pattern-language/src/mod.ts:7` re-exports ten dialog symbols missing from `compiler/src/table.rs:65–67` onward. `base/pattern-language/test/table-parity.test.ts:146–173` skips without Cargo permission.                                                                                                                                                                                                                                              | Separate plain-evaluation helpers from the public authoring entry or implement the intended exports and lowering in Rust. Run parity with Cargo permission in CI.                                                                                                                 |
| P1 · CORE-17 and M10.6                                | Run. `.github/workflows/compiled-row-core.yml:105–110` enforces a budget exceeded by 133,332 bytes. `server/tests/two_servers.rs:1594–1598,1626–1647` checks overlap and bytes but cannot qualify latency.                                                                                                                                                                                                                                                        | Apply the measurement and reduction plans in sections 4 and 5. Record any owner hold separately from CI behavior.                                                                                                                                                                 |
| P2 · SERVER-6, SHARE-18                               | Trace. `tasks/check-host-boundary.ts:11–27,48–50` omits both shell trees. `runtime/shell/src/row/join-link.ts:41–49` independently derives the same Home step as `base/pattern-language/fidelity/home-protocols/protocols.ts:6–17,75`. This duplicates client protocol logic.                                                                                                                                                                                     | Publish one shared step encoder, test its bytes across clients and cover the two row shell trees with a scoped host check.                                                                                                                                                        |

### Origin of the three M11.6 check failures

**All three arose on the branch.**
`git diff --name-status 67f6d053c613...8318541e507c` reports both browser
importers, the row client, compiler and language manifests, the parity test and
both sides of the declaration comparison as additions. The browser drivers first
appear in `0bce4d3f1a` and `8c460ff2ae`. The cycle is compiler → language →
row-client → compiler. See `base/pattern-compiler/src/mod.ts:14` and
`runtime/row-client/scripts/typescript-compiler.ts:12` for the other two edges.
The graph checks count the drivers as production. Moving the nine edges removes
the shared cause.

The native language table arrived in `67b72eba68`. The export in `bd3dbfce4c`
adds DialogBudget, DialogCall, DialogMessage, DialogOptions, DialogTool,
agentDialog, dialogPrompt, llmDialog, toolSchemas and toolsFromExports. The
actual diff at line 173 lists those ten. Reproduce with
`deno test -A --frozen --shuffle=46 base/pattern-language/test/table-parity.test.ts`.
The seven TypeScript dialog steps and eleven Rust dialog tests pass
independently. The offending imports and export change precede M11.6 on this
branch. The exact failed edges and comparison could not exist on the base. The
comparison establishes provenance only for these failures.

### Protocol and durability evidence

| Requirement           | Observed boundary and remaining qualification                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| CONN-2/6              | C `17-connection-and-compatibility.md:39–44,85–91` specifies kind, length and a tagged **tail**. `abi/src/wire.rs:66–92` has extension and required-tag readers. Event fields in `server/src/protocol.rs:540–561` and browser delivery at `abi/src/browser/mod.rs:139–176,386–405` still have ordered prefixes. Unknown-field and kind vectors pass at `server/tests/protocol.rs:170,293,320`. Fully unordered bodies would be a stronger requirement. I did not enumerate every decoder or run Swift.                                                             |
| ADDR-6, CALL-11–14/23 | `server/src/directory/create.rs:304–318` stores ID separately from plan. `store/src/instances/mod.rs:183–190` mints from space, genesis ingress, lineage site and ordinal. `server/tests/source.rs:2811,2959,3012,3147` exercises stable roots and receipt replay. `store/src/schema/outcome.rs:36–65,79–95`, `server/src/protocol.rs:331–346` and `runtime/row-client/src/protocol/outcome.ts:103` use typed classes and details. `abi/tests/outcomes.rs:6,76,101,120` passed. These are sampled constructors.                                                    |
| STORE-19, CALL-23     | `store/src/binding/mod.rs:514`, `store/src/binding/connection.rs:138–145` configure WAL/FULL. `store/src/sequencer/mod.rs:569–600` wraps `store/src/sequencer/commit.rs:108–158` for rows, outcomes, outbox and positions before image publication. `server/tests/outcomes_query.rs:763–832` terminates a child between sync and reply. The first receipt survives. The second queued action is absent and succeeds on resend. That schedule covers process loss. Device power loss remains untested.                                                              |
| Space and membership  | `exec/src/space_instance/journal.rs:52–56,118–167` syncs and trims a torn tail. `exec/tests/space_instance.rs:652–669` covers projection repair. `server/tests/spaces_directory.rs:1185` covers a grant interrupted before receipt publication. `store/src/members.rs:258–264,286–296` and `store/src/invitations/journal.rs:132–133,202–235,250–252,348–355` coordinate SQLite, `.invitations` and `.members` with repair. `store/tests/invitations.rs:282,664` covers interrupted persistence and restore. Retain the journal set together in backup rehearsals. |
| LIFE-62               | The relevant durable object is SQLite `plan_history`. `store/src/binding/source.rs:426,502` creates history, lines 186–214 attach the separate statement transactionally, and lines 218–243 read it. A history row may exist before its statement. `store/tests/crash/source.rs:787–825` covers interrupted attachment, retry and reopen. I found no separate `.succession` file to restore.                                                                                                                                                                       |
| EFFECT-10–17          | `store/src/outbox.rs:230–233,620–647` records journal and response work. `exec/src/outbox/mod.rs:314–340` distinguishes recorded egress from uncertain non-repeatable sends. `server/tests/effects_outbox.rs:449–535,811` exercises interruption and restoration with a test sink. `server/tests/connectors_http_model.rs:340–399` checks the key across a loopback retry. A provider still has to honor that key. The dispatcher tests open it directly (`server/src/connectors/mod.rs:106–117,147–158,244–282`).                                                 |

## 3. Owner decision register for pending rulings

The source snapshot has **149 concrete occurrences, 53 requirement IDs and 46
files**. Of those, 147 occurrences are in code and tests and two in
documentation. A repository-wide search finds 128 matching lines, including
three generic documentation lines and several lines with multiple IDs. There are
zero markers with the obsolete NEEDED suffix. To repeat without counting this
document, run `git grep -nE 'RULING-(PENDING|NEEDED)' 8318541e507c` and count
each concrete parenthesized ID individually. The generic references are in
`docs/plans/compiled-row-runtime/README.md:132`, `m0-controls-and-floors.md:259`
and `m3-one-vote.md:119` in that directory.

LABEL-97 spans five rows to keep its 35 occurrences readable. A row records a
decision to confirm or reconcile, not necessarily a distinct unruled policy. The
owner should match each to a ruling or explicitly accept the implementation
before D19 (`08-labels-and-policy.md:806–853,915–924`, C version lines 835–839
and 921–943). The table indexes marked sites only. For example, C also discusses
READ-6, CALL-21 and IDENT-21 without a corresponding concrete marker here.
Reconcile the built set separately.

**Settings.** Each named column entry is specified off by default. A dash means
no separate switch listed for that decision. Rust derives defaults for
succession (`kernel/src/succession.rs:10–13,48–49`), open invitations
(`store/src/invitations/mod.rs:55–59,219–222`) and sender support
(`server/src/directory/create.rs:28–35`). The source snapshot's settings table
has three entries. C adds sender and open invitations. The two exact names
`release_by_gesture` and `skip_for_integrity` appear only in prose in this tree.
Treat their deployment wiring and off/on behavior as unconfirmed. Do not infer
configuration from a marked function or a fixture.

| ID        | Proposed switch, default off | Owner decision                                                                                       | Repository file and lines                                                                                                                                                                                                                                                                                                                                                      |
| --------- | ---------------------------- | ---------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| ADDR-15   | —                            | Confirm the same absent result for unreadable and deleted targets, including former members.         | `runtime/core/server/src/resolve/mod.rs:65`                                                                                                                                                                                                                                                                                                                                    |
| ADDR-17   | —                            | Decide whether readers may see the name and bound identifier independently of the target.            | `runtime/core/store/src/names/mod.rs:92`                                                                                                                                                                                                                                                                                                                                       |
| IDENT-1   | —                            | Ratify the ML-DSA-65 principal identifier and canonical encoding.                                    | `runtime/core/identity/src/lib.rs:2` `runtime/row-client/src/identity/principal.ts:3`                                                                                                                                                                                                                                                                                          |
| IDENT-2   | —                            | Confirm one principal type for people, profiles, agents and services.                                | `runtime/core/identity/src/lib.rs:29` `runtime/row-client/src/identity/principal.ts:3`                                                                                                                                                                                                                                                                                         |
| IDENT-3   | —                            | Keep device keys distinct from principals in labels and partitions.                                  | `runtime/core/server/src/session/chain.rs:124`                                                                                                                                                                                                                                                                                                                                 |
| IDENT-4   | —                            | Confirm how signing key and chain establish the session principal.                                   | `runtime/core/identity/src/delegation.rs:233` `runtime/core/server/src/session/chain.rs:81` `runtime/row-client/src/identity/delegation.ts:422`                                                                                                                                                                                                                                |
| IDENT-5   | —                            | Ratify the canonical signed delegation fields and identifier.                                        | `runtime/core/identity/src/delegation.rs:96` `runtime/core/identity/src/delegation/wire.rs:3` `runtime/row-client/src/identity/delegation.ts:63`                                                                                                                                                                                                                               |
| IDENT-6   | —                            | Set the scope dimensions and the meaning of empty bounds.                                            | `runtime/core/identity/src/delegation.rs:18,81` `runtime/row-client/src/identity/delegation.ts:37`                                                                                                                                                                                                                                                                             |
| IDENT-7   | —                            | Ratify chain composition and narrowing across every scope dimension.                                 | `runtime/core/identity/src/delegation.rs:81,233` `runtime/row-client/src/identity/delegation.ts:210,422`                                                                                                                                                                                                                                                                       |
| IDENT-8   | —                            | Set maximum lifetimes and validity checks by kind.                                                   | `runtime/core/identity/src/delegation.rs:123` `runtime/core/server/src/session/chain.rs:26` `runtime/row-client/src/identity/delegation.ts:347`                                                                                                                                                                                                                                |
| IDENT-9   | —                            | Decide when a representative's gesture counts for the represented principal.                         | `runtime/core/identity/src/delegation.rs:246` `runtime/core/server/src/session/chain.rs:124,212` `runtime/row-client/src/identity/delegation.ts:432`                                                                                                                                                                                                                           |
| IDENT-10  | —                            | Ratify device-key custody and the representation lifecycle.                                          | `runtime/row-client/src/identity/delegation.ts:302`                                                                                                                                                                                                                                                                                                                            |
| IDENT-11  | —                            | Define the sole perpetual profile control statement.                                                 | `runtime/core/identity/src/delegation.rs:110` `runtime/row-client/src/identity/delegation.ts:222,331`                                                                                                                                                                                                                                                                          |
| IDENT-12  | —                            | Confirm isolation of the selected principal from the controller's other roles.                       | `runtime/core/identity/src/delegation.rs:246` `runtime/core/server/src/session/chain.rs:73` `runtime/core/server/src/session/lifecycle.rs:331` `runtime/row-client/src/identity/delegation.ts:432`                                                                                                                                                                             |
| IDENT-13  | —                            | Set the acting principal through mixed delegation chains.                                            | `runtime/core/identity/src/delegation.rs:265` `runtime/core/server/src/session/chain.rs:124` `runtime/row-client/src/identity/delegation.ts:447`                                                                                                                                                                                                                               |
| IDENT-14  | —                            | Define the issuer's access intersected with the final scope.                                         | `runtime/core/identity/src/delegation.rs:270` `runtime/core/server/src/session/chain.rs:130,162,177` `runtime/row-client/src/identity/delegation.ts:452`                                                                                                                                                                                                                       |
| IDENT-15  | —                            | Confirm the limits on human evidence and acts reserved to the issuer.                                | `runtime/core/identity/src/delegation.rs:206` `runtime/core/server/src/session/chain.rs:202,212` `runtime/row-client/src/identity/delegation.ts:473`                                                                                                                                                                                                                           |
| IDENT-16  | —                            | Set the actor and on-behalf-of provenance recorded on writes.                                        | `runtime/core/server/src/session/chain.rs:51,202`                                                                                                                                                                                                                                                                                                                              |
| IDENT-17  | —                            | Confirm enforcement and lifetime of a session's self-imposed ceiling.                                | `runtime/core/identity/src/delegation.rs:275` `runtime/core/server/src/session/chain.rs:81,139,177` `runtime/core/server/src/session/lifecycle.rs:331` `runtime/row-client/src/identity/delegation.ts:458`                                                                                                                                                                     |
| IDENT-18  | —                            | Ratify issuer-home revocation records and their persistence.                                         | `runtime/core/identity/src/delegation.rs:170,206` `runtime/core/server/src/session/chain.rs:17,248` `runtime/core/server/src/session/lifecycle.rs:152` `runtime/row-client/src/identity/delegation.ts:90`                                                                                                                                                                      |
| IDENT-19  | —                            | Decide whether a valid unlisted delegation needs registration.                                       | `runtime/core/identity/src/delegation.rs:234` `runtime/row-client/src/identity/delegation.ts:318`                                                                                                                                                                                                                                                                              |
| IDENT-20  | —                            | Set revalidation points for operations, renewal and idle subscriptions.                              | `runtime/core/identity/src/delegation.rs:233` `runtime/core/server/src/session/chain.rs:151` `runtime/core/server/src/session/lifecycle.rs:163,365` `runtime/row-client/src/identity/delegation.ts:422`                                                                                                                                                                        |
| IDENT-22  | —                            | Ratify the delegation-only handoff to another program.                                               | `runtime/row-client/src/identity/delegation.ts:302`                                                                                                                                                                                                                                                                                                                            |
| IDENT-23  | —                            | Confirm the exclusive identifier and signature suite under D30.                                      | `runtime/core/identity/src/delegation/wire.rs:3` `runtime/core/identity/src/lib.rs:2` `runtime/core/server/src/session/chain.rs:81` `runtime/row-client/src/identity/principal.ts:3`                                                                                                                                                                                           |
| LABEL-80  | —                            | Specify the existence label for a missing row and what the relation declares.                        | `runtime/core/exec/src/cfc/mod.rs:206` `runtime/core/exec/src/runtime/machine/state.rs:210` `runtime/core/reference/src/plan_exec/machine/state.rs:62,104`                                                                                                                                                                                                                     |
| LABEL-92  | `skip_for_integrity`         | Decide strict versus skip for missing integrity, including collection members, and label the result. | `base/pattern-compiler/src/lower/expressions/body.ts:604,1845` `docs/specs/compiled-row-runtime/08-labels-and-policy.md:817` `runtime/core/exec/src/eval/query.rs:204` `runtime/core/exec/src/label_test/mod.rs:31` `runtime/core/exec/src/runtime/machine/state.rs:750` `runtime/core/kernel/src/clearance.rs:74` `runtime/core/reference/src/plan_exec/machine/state.rs:631` |
| LABEL-93  | —                            | Confirm suppression of handlers when required input integrity is missing and label the outcome.      | `runtime/core/exec/src/label_test/mod.rs:31`                                                                                                                                                                                                                                                                                                                                   |
| LABEL-94  | `release_by_gesture`         | Define which reviewed gesture releases the reference's location label.                               | `runtime/core/exec/src/label_test/gesture.rs:33`                                                                                                                                                                                                                                                                                                                               |
| LABEL-97  | `successor_trust`            | Decide eligible signers, delegated authority and the same-bundle case.                               | `docs/plans/compiled-row-runtime/m11-lifecycle-and-rewrite.md:214` `runtime/core/exec/src/upgrade/succession/trust.rs:1,127,164,177,196,252,278`                                                                                                                                                                                                                               |
| LABEL-97  | `successor_trust`            | Ratify the canonical claim and evidence encoding.                                                    | `runtime/core/ir/src/plan/codec.rs:1116,1144` `runtime/core/ir/src/plan/mod.rs:819,834` `runtime/core/ir/src/plan/tests.rs:1526`                                                                                                                                                                                                                                               |
| LABEL-97  | `successor_trust`            | Set revocation and endorsement scope across signed lineage hops.                                     | `runtime/core/kernel/src/succession.rs:1,10,32,48` `runtime/core/kernel/src/trusted.rs:15,133,206` `runtime/core/kernel/src/trusted/succession.rs:1,15,21,45,57,67,89`                                                                                                                                                                                                         |
| LABEL-97  | `successor_trust`            | Confirm how the host presents and verifies statements.                                               | `runtime/core/server/src/source/succession.rs:2` `runtime/core/verify/src/lib.rs:8` `runtime/core/verify/src/plan/tests.rs:351`                                                                                                                                                                                                                                                |
| LABEL-97  | `successor_trust`            | Ratify the contiguous chain and signer checks.                                                       | `runtime/core/verify/src/succession.rs:26,49,67,124` `runtime/core/verify/tests/succession.rs:1`                                                                                                                                                                                                                                                                               |
| LIFE-19   | —                            | Confirm fresh-write integrity and provenance on undo and recovery.                                   | `runtime/core/store/src/history/policy.rs:501`                                                                                                                                                                                                                                                                                                                                 |
| LIFE-22   | —                            | Confirm live grants and revocations on branches.                                                     | `runtime/core/store/src/history/branch.rs:305`                                                                                                                                                                                                                                                                                                                                 |
| LIFE-24   | —                            | Define owner recovery with current authority after restore.                                          | `runtime/core/store/src/history/recovery.rs:38`                                                                                                                                                                                                                                                                                                                                |
| LIFE-72   | —                            | Decide owner access to the bundle of an uninstantiated lineage.                                      | `runtime/core/exec/src/space_instance/admin.rs:699`                                                                                                                                                                                                                                                                                                                            |
| READ-16   | —                            | Set the visibility of positions, cursors and continuation metadata.                                  | `runtime/core/server/src/describe/delivery.rs:109`                                                                                                                                                                                                                                                                                                                             |
| SHARE-3   | —                            | Ratify the invitation record and membership grant terms.                                             | `runtime/core/store/src/invitations/mod.rs:201`                                                                                                                                                                                                                                                                                                                                |
| SHARE-4   | `invitation_by_secret`       | Decide whether secret possession can bind an otherwise unnamed recipient.                            | `runtime/core/store/src/invitations/mod.rs:219`                                                                                                                                                                                                                                                                                                                                |
| SHARE-9   | —                            | Confirm redemption consent and atomic membership and use accounting.                                 | `runtime/core/exec/src/space_instance/invitations.rs:433` `runtime/core/store/src/invitations/mod.rs:319`                                                                                                                                                                                                                                                                      |
| SHARE-11  | —                            | Choose preview disclosures before membership.                                                        | `runtime/core/store/src/invitations/mod.rs:289`                                                                                                                                                                                                                                                                                                                                |
| SHARE-14  | `sender_role`                | Decide whether a declared verb admits a sender without read access.                                  | `runtime/core/exec/src/space_instance/sender.rs:22`                                                                                                                                                                                                                                                                                                                            |
| SHARE-16  | `sender_role`                | Set the label bound on a sender's write.                                                             | `runtime/core/exec/src/space_instance/sender.rs:57`                                                                                                                                                                                                                                                                                                                            |
| SPACE-10  | `sender_role`                | Ratify sender below reader and the role capabilities.                                                | `runtime/core/exec/src/space_instance/views.rs:34` `runtime/core/store/src/members.rs:48`                                                                                                                                                                                                                                                                                      |
| SPACE-11  | —                            | Specify how personal and everyone roles combine.                                                     | `runtime/core/exec/src/space_instance/views.rs:10`                                                                                                                                                                                                                                                                                                                             |
| SPACE-12  | —                            | Confirm equal powers for all current owners.                                                         | `runtime/core/exec/src/space_instance/views.rs:10`                                                                                                                                                                                                                                                                                                                             |
| SPACE-13  | —                            | Confirm the last-owner invariant and fixed home membership.                                          | `runtime/core/exec/src/space_instance/verbs.rs:190`                                                                                                                                                                                                                                                                                                                            |
| SPACE-14  | —                            | Confirm that keys and services receive no implicit membership.                                       | `runtime/core/exec/src/space_instance/views.rs:11`                                                                                                                                                                                                                                                                                                                             |
| SPACE-15  | —                            | Set removal visibility at the next role check without label rewriting.                               | `runtime/core/exec/src/space_instance/views.rs:11`                                                                                                                                                                                                                                                                                                                             |
| SPACE-16  | —                            | Choose who may see the member list, change history and own role.                                     | `runtime/core/exec/src/space_instance/views.rs:96,122`                                                                                                                                                                                                                                                                                                                         |
| SPACE-18  | —                            | Define review for membership expansion, revocation and deletion.                                     | `runtime/core/exec/src/space_instance/evidence.rs:2`                                                                                                                                                                                                                                                                                                                           |
| SPACE-23  | —                            | Decide the visibility and permanence of tombstones.                                                  | `runtime/core/exec/src/space_instance/mod.rs:218`                                                                                                                                                                                                                                                                                                                              |
| SPACE-25  | —                            | Define acceptable review evidence for a verb without a template, including terminal prompts.         | `runtime/core/exec/src/space_instance/evidence.rs:3`                                                                                                                                                                                                                                                                                                                           |
| XSPACE-21 | —                            | Set mirror lease verification, skew allowance and expiry.                                            | `runtime/core/exec/src/mirror/mod.rs:64`                                                                                                                                                                                                                                                                                                                                       |
| XSPACE-22 | —                            | Ratify labeled projection pushes and local application.                                              | `runtime/core/exec/src/mirror/mod.rs:385`                                                                                                                                                                                                                                                                                                                                      |
| XSPACE-34 | —                            | Decide whether a confirmation survives later revocation until its signed window closes.              | `runtime/core/store/src/fence/coordinator.rs:59`                                                                                                                                                                                                                                                                                                                               |

### What the checks establish

- `deno task check-cfc-correspondence` passed against `239fc839` with 25
  manifest rows, two reported kernel files and 679 citations in 95 files. The
  Rust decision header/import check selects `kernel/src/decisions/`
  (`tasks/check-cfc-correspondence.ts:39–46,78,542–573`). The broader governed
  set at lines 112–129 has separate marker rules. This does not prove function
  bodies, all kernel paths, or compliance of the entire host. Classify proposed
  semantics through the correspondence procedure before sign-off.
- The stated model distinguishes an installation record from trust.
  `exec/src/upgrade/succession/trust.rs:196–199,242–256` and
  `kernel/src/trusted/succession.rs:67–74` identify the opt-in decision.
  `server/tests/source.rs:1719–1743` uses a fixture emitter for the signed
  restart case. Real compiler coverage at line 805 is separate. LIFE-19, LIFE-22
  and LIFE-24 have history test anchors in
  `store/tests/history.rs:245,385,479,701`. No universal integrity or
  current-grant guarantee follows from these runs.
- For IDENT-1/23 and D30 use C `22-identity-and-delegation.md:29–52`. The named
  role entry is `exec/src/roles.rs:70`, with its space adapter at
  `exec/src/space_instance/views.rs:10–15`. The harnesses for device, guest and
  embedding behavior are `runtime/lib-shell/test/row-shell.test.ts:204,334` and
  `runtime/shell/test/row-shell.test.ts:216,302,410,438`. Independent
  confirmation of Ed25519 exclusion, verifier and role exclusivity,
  SPACE-25/CLIENT-65 replay and forgery resistance, IDENT-15/22 isolation, and
  LABEL-33/DATA-61/SHARE-8/11 disclosure behavior remains outstanding.
- C `23-sharing-and-invitations.md:79–86` expressly requires a transient
  fragment removed before the first request. The brief's absolute ban on
  fragments conflicts with that contract. Resolve the intended product
  requirement before acceptance. The shell tests use an injected client and
  cannot certify end-to-end secret handling in storage, telemetry or replies.

## 4. CORE-17 browser size

**Measured with Binaryen 132.** From `runtime/core` I ran
`cargo tree --locked -p commonfabric-core-wasm --target wasm32-unknown-unknown`
and repeated with `--no-default-features`. The first graph includes tooling.
Production disables it (`wasm/Cargo.toml:10–15`, `wasm/build-browser.sh:28–31`).
The ABI links exec, IR, kernel, oplib, store and verify. Counting dependencies
would misattribute proc macros and build dependencies to the delivered module.

| Local stage            | Raw bytes | Gzip bytes | Gzip saved at this stage |
| ---------------------- | --------: | ---------: | -----------------------: |
| Cargo wasm-release     | 1,174,978 |    426,435 |                        — |
| wasm-opt deduplication | 1,031,742 |    402,779 |                   23,656 |
| Layout and outlining   | 1,007,012 |    383,332 |                   19,447 |

Reproduce with `bash wasm/build-browser.sh target/row-browser.wasm` and
`./check-wasm-size.sh --enforce --browser-abi target/row-browser.wasm`. The ABI
check completed and size enforcement failed. Strictly below 250,000 requires
saving **133,333 more bytes** (34.8%). At the README's 20 Mbit/s assumption, the
excess alone costs approximately 53 ms. The workflow contains an enforcing step
even if optimization work is on hold.

### Where the compressed bytes go

Approximate attribution by defining Rust namespace, in descending order. The
five largest **code** groups follow. Non-function sections are shown separately.
Each gzip share estimates a contribution. Actual savings require a fresh build.

| Group                  | Approx. gzip bytes | Representative source and first experiment                                                                                                                                                    |
| ---------------------- | -----------------: | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. exec                |            125,300 | `exec/src/client/mod.rs:869`, `exec/src/runtime/machine/operations.rs:310`. Share common submission and dispatch paths across specializations. Keep prediction and replay behavior identical. |
| 2. verify              |             41,000 | `verify/src/plan.rs:455`, `verify/src/plan/body.rs:366`. Factor repeated instruction shape and section checks into shared readers. Retain all validation and compare rejection results.       |
| 3. oplib               |             35,200 | `oplib/src/collections/array.rs:77`, `oplib/src/collections/regexp/mod.rs:156`. Share iteration and argument conversion while preserving fuel, Unicode and expression semantics.              |
| 4. Rust core           |             33,100 | Iterator specializations, string helpers and drop glue. Compare concrete slice loops at repeated decode and validation sites with the existing iterator chains.                               |
| 5. IR                  |             29,500 | `ir/src/plan/codec.rs:142–170,458–486`. Share decoding of common operation and query operand layouts. Verify byte equality on the canonical corpus.                                           |
| Other sections         |             32,700 | Separate data, strings, tables and structural overhead before touching constants.                                                                                                             |
| Next code group, alloc |             28,600 | Repeated vector cloning and destruction. Measure borrowing and shared buffers in frame construction.                                                                                          |

**Attribution method.** A companion wasm-release link retained names with
`-C strip=debuginfo -C link-arg=--compress-relocations`. All 5,739 function
lengths matched the stripped Cargo module. I attached the name section to the
production input, retained names through the same Binaryen passes, demangled
with wasm-tools and followed function indices through
`wasm/layout.py:189,229,273,326`. For the 5,072 final bodies I attributed each
gzip byte to the function at the current decompressed offset while streaming the
gzip data one byte at a time. The symbolized reconstruction after removing
custom sections had equal raw size and **383,317** gzip bytes, 15 fewer than
production. Ordering and merged bodies can change with symbols. Inlining, shared
dictionaries and block headers make exact per-crate gzip savings unknowable from
this breakdown. Count a saving only on the stripped artifact after each isolated
change.

**Decision sequence.** Start with exec and duplicate generic code across crates.
Even eliminating the entire estimated exec group alone would miss the goal.
Measure the other changes independently and together. Keep the eight startup
exports, zero imports, CORE-16 components and reference agreement
(`04-core-execution.md:139–151`, `check-wasm-size.sh:29–48`). Rerun browser
cold-open, first prediction, offline replay and plan validation for each
candidate. If the measured changes fall short, return to the owner with startup
traces before considering separately loaded features. Count all bytes required
for the first screen. No demonstrated patch closes the gap yet.

## 5. M10.6 fanout

The supplied 78.99 ms is **23.99 ms over** the target. I did not find its raw
sample series. I ran the release diagnostic in `runtime/core` with
`cargo test --locked --release -p commonfabric-core-server --test two_servers m10_6 -- --nocapture`.
Two test processes used a proxy and a prepared hand-built plan
(`server/tests/two_servers.rs:117`). These are diagnostic medians of nine
repeated calls per delay, on a shared machine during other work. They are
insufficient for a qualifying benchmark.

| Injected RTT | 20 spaces | Elapsed minus nominal RTT | One space, 100 rows | One space, 10,000 rows |
| -----------: | --------: | ------------------------: | ------------------: | ---------------------: |
|         0 ms | 22.603 ms |                 22.603 ms |            2.988 ms |               3.088 ms |
|        20 ms | 45.847 ms |                 25.847 ms |           28.525 ms |              31.048 ms |
|        50 ms | 82.850 ms |                 32.850 ms |           64.852 ms |              66.119 ms |

The 55 ms target allows 5 ms beyond nominal propagation. Even the zero-delay
fanout used 22.603 ms. At 50 ms a single request already missed 55 ms, so
removing just the extra 19 calls would not suffice under these conditions. The
10.247 ms difference between the 50 ms residual and the zero-delay median cannot
be assigned to cryptography or CPU. It includes unknown proxy and scheduling
costs. The proxy recorded 333,640 bytes for 20 requests and replies, 16,682 per
pair, plus a separate 21,342-byte handshake. These counts cover test frames and
exclude TCP overhead.

**Critical path.** Connection reuse and one wave are already present.
`server/src/peers/client.rs:271–296` spawns a preparation thread per request,
joins every job before the first write, then writes all frames before waiting.
The reader serially receives and verifies frames per direction
(`server/src/peers/client.rs:143–193`, `server/src/peers/wire.rs:108–141`). The
test source spawns workers and prepares a plan per stage
(`server/tests/two_servers.rs:387–420,668–675`). The proxy starts one thread per
frame and sleeps half an RTT (`server/src/peers/proxy.rs:126–174`). That is 40
additional thread starts. One wave proves overlap. Dispatch span remains
unknown. The diagnostic has no timing breakdown to identify a single dominant
cause.

**First change to test.** Replace the proxy's per-frame threads with a deadline
queue per direction. Calibrate an empty exchange at each delay. Timestamp
preparation, first and last write, receiver queue, verification, plan
preparation, execution, reply and last decoded result. Then compare bounded
reusable workers that send each completed request immediately and restore result
order by index. Separately cache immutable verified plans by identity and
measure one batch per peer. Alternate each candidate against the baseline. Keep
the wire contract fixed. A session MAC would be a protocol decision requiring
measured justification and owner review.

**Qualification.** The harness reuses the prepared batch
(`server/tests/two_servers.rs:1144–1168`). It creates 20 small spaces, then
replaces only the first with 10,000 rows before fanout (lines 686–700 and
1600–1603). It takes maximum peak across repetitions, prints no fanout compute
split and reports no p95 (lines 1626–1647). Run homogeneous cohorts at both
scales, verify overlap per trial, and report first, changed and new-viewer reads
separately from repeats. Require at least 30 fresh samples for median and 300
for p95, empty RTT calibration, floors and matched M6 controls. The cold-view
target is 55/90 ms and the parked-disk target is 70/130 ms
(`01-targets-and-measurement.md:90–98,281–309,598–607`,
`m10-two-servers.md:121–133`). A passing diagnostic is insufficient for either.

## 6. Integration seam matrix

**Live** means the stated operation crosses a real local server or process
boundary. **Component** means in-process, fixture, or injected client.
**Partial** means one boundary works while the user journey remains open. “Read”
denotes static evidence only. No row grants blanket production certification. C
package boundaries follow C
`docs/plans/compiled-row-runtime/contracts-lane.md:73–371`.

| Seam                            | Evidence and status                                                                                                                                                                                                                                                                                | What remains                                                                                                                    |
| ------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| M0–1 foundations                | The catalog matched 290 test assignments and 30 harness tests passed. `runtime/core/README.md:12–19,59–82` distinguishes catalog coverage from measured floors.                                                                                                                                    | No new floor campaign or hardware qualification. M0.8 marker gate outstanding.                                                  |
| M2–3 store and event            | Live. `server/tests/outcomes_query.rs:292,763` and `server/tests/source.rs:3012` exercise durable invocation, restart and minted rows.                                                                                                                                                             | Rehearse backup and device-level durability separately.                                                                         |
| M4–5 views and composition      | Read. `tests/recompute/mod.rs:259,471`, `tests/composition/mod.rs:30,58`, `exec/tests/execution.rs:98,296` compare view behavior and exercise prediction.                                                                                                                                          | Rerun full differential and browser workloads on the selected rewrites.                                                         |
| M6 many spaces                  | Partial. `server/src/http.rs:816–849` selects either directory creation or the configured pool. `server/tests/live_multi_space.rs:31,170` exercises the latter. All 15 many-space tests passed, including parked summaries and neighbor interference (`server/tests/many_spaces.rs:365,811,1089`). | Test parking, contention and first frame in the former.                                                                         |
| M7–8 compiler to browser        | Partial. Native compiler and row-plan checks passed. The production ABI builds and exceeds budget. `runtime/row-client/integration/rust-compiled.browser.test.ts:1` names the development-shell test.                                                                                              | Restore declaration parity. Browser integration and first-screen comparisons were not rerun.                                    |
| C.0–3 driver, session, builds   | Live. `server/tests/protocol.rs:170,293,320`, `server/tests/sessions.rs:301,345,456`, `server/tests/builds_assets.rs:299,427` and the conformance driver pass.                                                                                                                                     | Exercise replacement through the actual shell entry point.                                                                      |
| C.4–5 address and resolve       | Live. `server/tests/resolve.rs:256,336,655` and `server/tests/source.rs:2811` exercise permanent IDs, restore and socket resolution.                                                                                                                                                               | Extend the created-root case through its first frame.                                                                           |
| C.6 describe/read               | Live configured space. `server/tests/describe_read.rs:485,587,633` covers follow, once and projection.                                                                                                                                                                                             | Directory-created application views remain separate.                                                                            |
| C.7 outcomes                    | Live configured space. `server/tests/outcomes_query.rs:292,763` and `server/tests/source.rs:3147` exercise process loss and refusal redelivery.                                                                                                                                                    | Repeat on each new administration verb.                                                                                         |
| C.8a/b membership and creation  | Live for reserved instance. `server/tests/spaces_directory.rs:364,666,1084,1185` covers creation, deletion, resolution and receipt repair.                                                                                                                                                         | Route application work through the same durable space.                                                                          |
| C.9 delegation                  | Partial. `server/tests/delegations.rs:610,626,722` covers representation and renewal. Principal-only sockets explicitly decline unsupported scopes.                                                                                                                                                | Complete the delegated client journey in C.11b and C.18.                                                                        |
| C.10a/b invitations and senders | Component. `exec/tests/invitations_senders.rs:413,811` and `store/tests/invitations.rs:282,664` exercise persistence.                                                                                                                                                                              | Test actual invitation transport, redemption and sender offer.                                                                  |
| C.11a/b administration          | Component. `exec/tests/space_admin.rs:428,494,858` covers conditional save, retry and rehearsal.                                                                                                                                                                                                   | Directory socket exposure is outstanding at this commit.                                                                        |
| C.12 and M11.5 CLI              | Live adapter. `runtime/cli/commands/root.ts:125–127`, `runtime/cli/lib/row/live.test.ts:148,364–389` and the C.18 cf adapter.                                                                                                                                                                      | CLI adapter success covers a subset of the complete operator workflow.                                                          |
| C.13 mount and inspector        | `runtime/fuse/row-mount/live.test.ts:23–26,92–104` calls the virtual filesystem against a local server when CARGO_TARGET_DIR is set. `runtime/state-inspector/row/inspector.test.ts:125,134–152` uses an offline database.                                                                         | Verify an actual OS mount and include applicable inspector and mount rows in the release matrix.                                |
| C.14 and M10                    | Partial. `server/tests/two_servers.rs:1176,1542,1585` exercises multiple processes, including a four-process case. The ignored test is the worker entry point.                                                                                                                                     | Stock deployment integration and qualifying timing remain open.                                                                 |
| C.15 shell                      | Component. `runtime/shell/src/row/update-controller.ts:57–80` accepts injected dependencies. The only direct boot caller found was `runtime/shell/test/row-shell.test.ts:413`.                                                                                                                     | Connect startup and prove join → first frame → build reload in a browser.                                                       |
| C.16 harness                    | Partial. `runtime/row-client/conformance/conformance.test.ts:75–84` exercises a direct key. `runtime/cf-harness/src/row-adapter/delegation.test.ts:317–364` supplies a scripted peer.                                                                                                              | Show a real harness job using a delegated session through the production entry point.                                           |
| C.17 shipped protocols          | Component. `base/pattern-language/fidelity/home-protocols/protocols.ts:66–93` sequences redemption, Home and root. Its native fixture keeps writers alive and uses an in-memory snapshot (`base/pattern-language/fidelity/home-protocols/README.md:62–79`).                                        | Demonstrate process restart between steps, the second leave cycle, and server-side offer processing with the recipient offline. |
| C.18 conformance                | Live run. `runtime/row-client/conformance/conformance.test.ts:207–227` passed nine aggregate checks and three named adapters (RowDriver, cf-harness, cf), with three pending.                                                                                                                      | Require zero pending across the intended surfaces. The kit's successful exit is insufficient.                                   |
| M9.1–8 effects                  | Component and loopback. `server/tests/connectors_http_model.rs:340–399`, `exec/tests/derived_requests.rs:435`, `exec/tests/streams.rs:113`, `exec/tests/dialogs_agents.rs:579`, `exec/tests/embeddings_search.rs:24`. The workload opens its own dispatcher (`workloads/effects/space.rs:128`).    | Exercise demand, delivery, streaming and completion from a stock server call.                                                   |
| M11.2/3/8 lifecycle             | Partial. `exec/tests/upgrade.rs:1491`, `store/tests/history.rs:245,385,479,701`, `server/tests/source.rs:805,1719,2022`.                                                                                                                                                                           | Join real compilation, signed succession and restart in one accepted deployment rehearsal.                                      |
| M11.1/4/6/7 rewrite             | Compilation only. `patterns-row/README.md:20–37` and `m11-lifecycle-and-rewrite.md:220–230`.                                                                                                                                                                                                       | Keep sibling parity and transition work outside the verified set until merged and exercised.                                    |

### Host scope and verification record

The host check passed for 454 files in 12 trees. A separate name search covered
server, row-client and both shell production trees. I found no Lunch Poll,
Topics or FabriChat application branch in the new row paths sampled. Home also
denotes a generic space (`server/src/exec_core/roots.rs:73–78`). The broader
shell already contains a FabriChat room case at
`runtime/shell/src/views/JoinView.ts:54` and home routing at
`runtime/shell/src/views/RootView.ts:634`. Neither file changed from the merge
base. Keep these separate from the row paths. The name scan cannot rule out
application-specific behavior expressed without recognizable names.

- Deno 2.9.8. Workspace type check, host boundary, CFC correspondence and row
  pattern compilation passed. The two graph gates and native declaration parity
  failed as detailed above. The shell, lib-shell and Home protocol suites passed
  23 steps. Live conformance passed all three test steps with the pending rows
  described above.
- Locked release Cargo tests passed for the compiler, ABI outcomes, executor
  dialogs, store history and invitations. Server suites passed for delegation,
  live multi-space operation, many spaces, protocol, sessions, assets,
  resolution, descriptions, outcomes, the creation directory, source, outbox,
  loopback connectors and two-server operation. The last suite had 16 passes and
  one ignored subprocess entry. The browser size check failed. All eight layout
  tests passed with Binaryen on PATH.
- The live CLI, virtual mount and offline inspector passed six steps with
  `CARGO_TARGET_DIR` set to this checkout's core target directory. No OS mount
  or deployment data was used.
- Repository-wide `deno fmt --check` and `deno lint` passed.
  `deno.jsonc:198–210` excludes docs, so the direct configured check selects no
  files. Use
  `deno fmt --no-config --check docs/development/compiled-row-audit-wave46.md`
  to check this report independently.
