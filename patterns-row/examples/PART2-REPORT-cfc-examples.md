# CFC examples and policy patterns

**1 rebuilt and passing, 16 blocked.** The list names 13 example directories
including the agent demo, plus four other targets. The 38 original test files
contain **264 pattern assertion steps and 46 helper expectations**. The table
counts each `assertion:` step, including repeated checks after different
actions. There are 255 distinct `assert()` call sites. Group chat adds 19
`expect()` calls in 15 unit tests and redaction adds 27 in 16. The table shows
those helper counts after a plus sign. Compound predicates count once.

Paths in the first column are relative to [patterns](../../patterns/). The last
column gives the first diagnostic from a minimal native probe, or the passing
test under [patterns-row](../). Brackets give the CLI's rule when available. The
other IDs identify the relevant
[compiled-row requirements](../../docs/specs/compiled-row-runtime/README.md). A
refusal to compile can be the required behavior, especially for an
unrepresentable policy. Probe passes earn no credit toward a rebuild.

| Original path                               | Assertions | Status            | Requirement and first diagnostic or passing test                                                                                                                            |
| ------------------------------------------- | ---------: | ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `examples/cfc-authorized-save/`             |          8 | Blocked           | LABEL-25, CLIENT-65, LIFE-79, LIFE-81, LIFE-83. Host button press gives `refused policy (Reason { class: Policy, detail: None })` and stops the test.                       |
| `examples/cfc-authorship-chat/`             |          8 | Blocked           | LANG-55, LANG-26, LABEL-11. `[Type error] unregistered component` for `cf-cfc-authorship`.                                                                                  |
| `examples/cfc-exchange-rules/`              |         42 | Blocked           | LANG-27, PLAN-50, LABEL-13. `[Unresolved type] expected a value export` at `exchangeRule` in every defining module. See breakdown below.                                    |
| `examples/cfc-group-chat-demo/`             |    46 + 19 | Blocked           | LANG-55, LANG-25, LABEL-11. `[Type error] unregistered component` for `cf-cfc-authorship` in the trusted conversation preview.                                              |
| `examples/cfc-input-cell-demo/`             |         18 | Blocked           | LANG-23, LABEL-9, PLAN-50. Both entries give `[PLAN-50] unresolved Confidential policy on entry#default.secret`.                                                            |
| `examples/cfc-render-policy-demo/`          |          5 | Blocked           | LANG-55, LABEL-9, LABEL-25. `[Type error] unregistered component` for `cf-cfc-render-boundary`.                                                                             |
| `examples/cfc-row-label-mailbox/`           |         13 | Blocked           | LABEL-36–40, LABEL-91, LANG-29. `[Unresolved type] no authoring export cfSqlite`.                                                                                           |
| `examples/cfc-row-label-records/`           |          8 | Blocked           | LABEL-36–39, LABEL-90, LANG-23. `[Unresolved type] no authoring export cfSqlite`.                                                                                           |
| `examples/cfc-spec-gallery/`                |         13 | Blocked           | LANG-55, LABEL-9, PLAN-50. `[Type error] unregistered component` for `cf-cfc-label`.                                                                                        |
| `examples/cfc-staged-publish/`              |          8 | Rebuilt & Passing | [examples/cfc-staged-publish/main.test.tsx](cfc-staged-publish/main.test.tsx) · **4/4**                                                                                     |
| `examples/cfc-trusted-component-examples/`  |         24 | Blocked           | LANG-55, LABEL-9, PLAN-50. `[Type error] unregistered component` for `cf-cfc-label` in the disclaimer gallery.                                                              |
| `examples/cfc-trusted-surfaces/`            |          2 | Blocked           | LANG-108, PLAN-91. `` [PLAN-3] outside bundle `../../system/cfc/trusted-surfaces/mod.ts` `` on the re-export.                                                               |
| `examples/cfc-agent-prompt-injection-demo/` |         23 | Blocked           | EFFECT-39–41, EFFECT-43–44, EFFECT-46. `[Unresolved type] no authoring export agent`. The actual `llmDialog()` ceiling gives `[PLAN-61] unknown dialog option`.             |
| `dev/test/cfc-trusted-write/`               |          9 | Blocked           | LANG-59, LIFE-78, LABEL-46–47. `[LIFE-78] unsupported or ill-typed pure test expression` binding `note.pinned` into the other pattern. Frozen has a separate blocker below. |
| `apps/budget-tracker/confidential.tsx`      |          3 | Blocked           | LANG-23, LABEL-9, PLAN-50. `[PLAN-50] unresolved Confidential policy on entry#default.expenses.description`.                                                                |
| `apps/redactor/policy.tsx`                  |    31 + 27 | Blocked           | LANG-27, PLAN-50, LABEL-13. `[Unresolved type] expected a value export` on `releaseRedactedDraft` at the call to `exchangeRule`.                                            |
| `showcase/inductor/pool/pool-policy.tsx`    |          3 | Blocked           | LANG-27, PLAN-50, LABEL-13, LABEL-46–47. `[Unresolved type] expected a value export` on `releaseThresholdConsensus` at the call to `exchangeRule`.                          |

## Staged Publish parity map

The [entry](cfc-staged-publish/main.tsx) saves both trimmed fields in one
gesture. The self-contained entry uses the same three action and surface pairs
in `TrustedActionUiContract` as the original. Following the
[system review pattern](../system/cfc/trusted-surfaces/review.tsx), each
promotion also checks both source signatures in the same transaction. In this
example the draft save signs **both** fields. A separate title save would change
the workflow.

| Original test                                                                                             | Native counterpart | Checks                                                                                                                                                             |
| --------------------------------------------------------------------------------------------------------- | ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [cfc-staged-publish.test.tsx](../../patterns/examples/cfc-staged-publish/cfc-staged-publish.test.tsx) · 5 | `snapshots`        | Initial name and rendered stage, saved pair, subsequent edits, stable review, published values, name, stage and rendered title                                     |
| [untrusted-stages.test.tsx](../../patterns/examples/cfc-staged-publish/untrusted-stages.test.tsx) · 3     | `untrusted`        | Unsigned save leaves the draft intact, signed save and review succeed, unsigned publish leaves both outputs empty and the name, rendered title and stage unchanged |

The suite adds unsigned review, wrong action, wrong surface and wrong evidence
checks. `uncertified` rejects unsigned source values at both promotions.
`resave` checks trimming and the rendered pairs after saving a second draft.
Together the four tests have 51 `sees()` checks and eight explicit refusals.

The original `trustedUi` steps map to signed `reviews()`. Tests fill the
rendered fields and inspect all three action attributes. A rendered button press
alone supplies no evidence. These results cover the original tests and do not
establish shell gesture delivery or full LIFE-40 activation parity.

## Exchange rule breakdown

All paths here are under
[examples/cfc-exchange-rules](../../patterns/examples/cfc-exchange-rules/). Each
probe uses the original rule declarations and rule set with a `Confidential`
field referencing `PolicyOf<typeof rules>`. For imported rules the defining
module stays separate. Every row is blocked at the same
`[Unresolved type] expected a value export` on `exchangeRule` (LANG-27, PLAN-50,
LABEL-13). Locations refer to the reduced probe.

| Original test stem    | Assertions | First location                 | Policy that must survive                                                                                                                                                   |
| --------------------- | ---------: | ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `direct-release`      |          2 | `probe.tsx:3:37`               | Add the space reader alternative only with role evidence.                                                                                                                  |
| `imported-policy`     |          2 | `direct-release.tsx:2:37`      | Retain the defining module's identity and subject.                                                                                                                         |
| `blessed-object`      |          3 | `probe.tsx:3:30`               | Release the object and counts from `countBallot` and refuse hand counts.                                                                                                   |
| `blessed-computation` |          4 | `probe.tsx:3:29`               | Release `tallyBallot` and refuse the other function and raw note.                                                                                                          |
| `derived-release`     |          6 | `blessed-computation.tsx:2:29` | Keep the tally public through derivations and refuse a mix with private input.                                                                                             |
| `custody-projector`   |          8 | `probe.tsx:3:30`               | Preserve the projector-only rule, proposal, incomplete seats and malformed or conflicting terms.                                                                           |
| `custody-answer-room` |          9 | `probe.tsx:3:30`               | Preserve the seal input witness, seal-only release, write-once terms and published answer. `cf-custody-answer` also gives `[Type error] unregistered component` (LANG-55). |
| `witnessed-chain`     |          8 | `probe.tsx:3:29`               | Require the submit → commit → tally witnesses. Refuse relay, appended vote, forged list and planted brief.                                                                 |

## Top Missing Features Blocking Remaining CFC Patterns

Ranked by the number of targets each feature reaches, then by the number of
original checks. Counts overlap where a pattern needs several features.

1. **Trusted CFC components and their rendered properties** (six targets).
   Authorship Chat rejects literal text and checks each claimed subject. Only
   Alice matches. Bob is a forged claim and Casey is unsigned. Its structured
   `authored-by` probe also gives
   `[PLAN-50] unresolved integrity requirement on entry#default.verifiedMessage`.
   Group Chat needs the same component for the actual message body, alongside
   per-user profiles, roster changes, admin revocation, imported claims and
   deterministic ordering. Its `group-chat-admin` endorsement compiles. Render
   Policy needs separate raw and trusted boundaries and both reveal and conceal.
   The worked gallery needs all 16 examples, including the bounded forward,
   separate send authorization and safe-link release. Both galleries need real
   label rendering. The answer room needs the host's custody answer.
2. **Exact confidentiality atoms and label compatibility** (six targets). The
   health resource and the two galleries' prompt-influence caveats each give
   `[PLAN-50] unresolved Confidential policy on entry#default.content`. The
   input seed and briefing need `demo-secret` on the secret while the city and
   climate remain independent. Budget needs `expense-note` on descriptions
   alone. Records needs `pii` on SSNs. LANG-23 and LABEL-9 require structured
   atoms. The three string labels need a specified equivalent before migration.
   Substituting a principal would change their meaning.
3. **Module-defined exchange rules and input witnesses** (three targets, eleven
   test entries across the exchange examples, redactor pattern tests and pool,
   plus helper coverage). Preserve the module digest and rule ownership.
   Redactor needs both reader display and release exclusively through
   `redactDraft`. The raw draft and restored reply must stay out of public
   prompts. Pool needs the contribution writer, author, nested private rules,
   seal, witness and threshold floor, including the planted list at the floor.
4. **Shared trusted modules in test bundles** (three targets). The
   [test loader](../../runtime/core/compiler/src/pattern_test/mod.rs) roots the
   bundle at the test directory. The landing page must re-export the system
   library. The same PLAN-3 error occurs on surface imports for the worked
   gallery and the send/publish, confirmation/release and process hosts. The
   disclaimer hosts need the label component above. Keep all 52 examples, decoy
   controls and ordered catalogs. A page-only test would omit the library
   contract.
5. **Data-derived row and column policies** (two targets). Native collection
   probes give
   `[PLAN-50] unresolved Confidential policy on entry#default.emails.body` for a
   row-local sender binding and
   `[PLAN-50] unresolved Confidential policy on entry#default.records.ssn` for
   the column. Preserve sender, all recipients, owner, DMARC-conditioned claims,
   alias origin, listing skip, aggregate refusal and insert validation. Both
   diagnoses must render while the SSN query fails closed.
6. **Dialog observation ceilings** (one target, 23 steps). A plain `llmDialog()`
   compiles. Adding either `observationMaxConfidentiality` or a typed `messages`
   binding independently gives the PLAN-61 error. Preserve both six-message
   histories, raw versus opaque results, higher-clearance delegation, both
   reasons for denying mail and zero deliveries.
7. **Protected references and malformed writes** (one target, nine steps). The
   reviewed pin and local writer refusals work in isolation. Passing
   `OnlyMe<string>` to a named child instead of binding it from the test gives
   `[PLAN-61] use an unscoped library input`. Keep the independent writer and
   the current-principal label. The pin accounts for five assertions. In
   `frozen.test.tsx` (four assertions) the digest edit gives
   `[PLAN-14] expected a stored row reference`. Record and tag replacement give
   `[Type error] String is not assignable to Record` and
   `[Type error] Number is not assignable to Array` (LANG-36, LANG-104). Static
   rejection cannot demonstrate the required commit refusals.
8. **Reviewed activations and expected press refusals** (one target, eight
   steps). Authorized Save's direct send is refused and a signed review
   succeeds. Both buttons bound to that verb give the same policy refusal,
   including the one with `data-ui-action="TrustedSaveTitle"`.
   `presses(...).refused("policy")` gives
   `[LIFE-78] invalid test step or outcome`. The
   [activation path](../../runtime/core/workloads/src/pattern_test/controls.rs)
   sends no review and requires commitment. A second direct send cannot
   establish the distinction between these two rendered buttons.

## Reproduction

Use the prebuilt `cf-row` for source base `f7039a7803`, SHA-256
`9b46952a8f5ce5e536411cff9ff1075af334ad74c35b23f5650196ca96238110`. The probes
use `cf-row test --json` on a local test importing a minimal entry from the same
directory. A plain entry and test pass before adding the isolated declaration,
component or step. Probe failures identify the first unsupported construct only.
No blocked source is included. The full run passes 234/234 tests across 85 files
at seed 0, including 4/4 in Staged Publish. The latter also passes at seed 85.

```sh
"$CF_ROW_BIN" test patterns-row/examples/cfc-staged-publish/main.test.tsx
find patterns-row -type f \( -name '*.test.ts' -o -name '*.test.tsx' \) -print0 |
  xargs -0 "$CF_ROW_BIN" test --json
```
