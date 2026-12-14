# CFC examples and policy patterns

**Wave 87b covers 4 of 17 suites and 26 of 264 original assertion steps.** The
exchange work adds no passing suites. The 13 blocked suites account for 238
steps and all 46 helper expectations. The native run passes **238/238 tests
across 88 files**, including **8/8** tests in the four CFC suites. Native tests
can group several original steps.

The list names 13 example directories including the agent demo, plus four other
targets. The 38 original test files contain **264 pattern assertion steps and 46
helper expectations**. The table counts each `assertion:` step, including
repeated checks after different actions. There are 255 distinct `assert()` call
sites. Group chat adds 19 `expect()` calls in 15 unit tests and redaction adds
27 in 16. The table shows those helper counts after a plus sign. Compound
predicates count once.

Paths in the first column are relative to [patterns](../../patterns/). The last
column gives a blocking diagnostic from a minimal native probe, or the passing
test under [patterns-row](../). Brackets give the CLI's rule when available. The
other IDs identify the relevant
[compiled-row requirements](../../docs/specs/compiled-row-runtime/README.md). A
refusal to compile can be the required behavior, especially for an
unrepresentable policy. Probe passes earn no credit toward a rebuild.

| Original path                               | Assertions | Status            | Requirement and first diagnostic or passing test                                                                                                                            |
| ------------------------------------------- | ---------: | ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `examples/cfc-authorized-save/`             |          8 | Rebuilt & Passing | [cfc-authorized-save/main.test.tsx](cfc-authorized-save/main.test.tsx) · **2/2**                                                                                            |
| `examples/cfc-authorship-chat/`             |          8 | Rebuilt & Passing | [cfc-authorship-chat/main.test.tsx](cfc-authorship-chat/main.test.tsx) · **1/1**                                                                                            |
| `examples/cfc-exchange-rules/`              |         42 | Blocked           | PLAN-50, LABEL-13, LABEL-67. All eight probes stop at module policy installation. See the exchange rule breakdown.                                                          |
| `examples/cfc-group-chat-demo/`             |    46 + 19 | Blocked           | LANG-25, LABEL-11. A signed profile save with `RepresentsCurrentUser` on the profile record gives `refused policy`.                                                         |
| `examples/cfc-input-cell-demo/`             |         18 | Blocked           | LANG-23, LABEL-9, PLAN-50. Both entries give `[PLAN-50] unresolved Confidential policy on entry#default.secret`.                                                            |
| `examples/cfc-render-policy-demo/`          |          5 | Blocked           | LANG-23, LABEL-9, PLAN-50. The health resource gives `[PLAN-50] unresolved Confidential policy on entry#default.content`. Trusted disclosure also needs release authority.  |
| `examples/cfc-row-label-mailbox/`           |         13 | Blocked           | LABEL-36–40, LABEL-91, LANG-29. `[Unresolved type] no authoring export cfSqlite`.                                                                                           |
| `examples/cfc-row-label-records/`           |          8 | Blocked           | LABEL-36–39, LABEL-90, LANG-23. `[Unresolved type] no authoring export cfSqlite`.                                                                                           |
| `examples/cfc-spec-gallery/`                |         13 | Blocked           | LANG-23, LABEL-9, PLAN-50. The prompt-influence caveat gives `[PLAN-50] unresolved Confidential policy on entry#default.content`.                                           |
| `examples/cfc-staged-publish/`              |          8 | Rebuilt & Passing | [examples/cfc-staged-publish/main.test.tsx](cfc-staged-publish/main.test.tsx) · **4/4**                                                                                     |
| `examples/cfc-trusted-component-examples/`  |         24 | Blocked           | LANG-23, LABEL-9, PLAN-50. The disclaimer gallery’s prompt-influence caveat gives `[PLAN-50] unresolved Confidential policy on entry#default.content`.                      |
| `examples/cfc-trusted-surfaces/`            |          2 | Rebuilt & Passing | [cfc-trusted-surfaces/main.test.tsx](cfc-trusted-surfaces/main.test.tsx) · **1/1**                                                                                          |
| `examples/cfc-agent-prompt-injection-demo/` |         23 | Blocked           | EFFECT-39–41, EFFECT-43–44, EFFECT-46. `[Unresolved type] no authoring export agent`. The actual `llmDialog()` ceiling gives `[PLAN-61] unknown dialog option`.             |
| `dev/test/cfc-trusted-write/`               |          9 | Blocked           | LANG-59, LIFE-78, LABEL-46–47. `[LIFE-78] unsupported or ill-typed pure test expression` binding `note.pinned` into the other pattern. Frozen has a separate blocker below. |
| `apps/budget-tracker/confidential.tsx`      |          3 | Blocked           | LANG-23, LABEL-9, PLAN-50. `[PLAN-50] unresolved Confidential policy on entry#default.expenses.description`.                                                                |
| `apps/redactor/policy.tsx`                  |    31 + 27 | Blocked           | PLAN-50 at `probe.tsx:3:76` for `policy.tsx#redactionRules`. Both rules resolve. The kernel lacks module-policy exchange.                                                   |
| `showcase/inductor/pool/pool-policy.tsx`    |          3 | Blocked           | PLAN-50 at `probe.tsx:3:76` for `pool-policy.tsx#poolRules`. The kernel lacks module-policy exchange. Writer and seal checks remain untested.                               |

## Wave 85c parity

- **Trusted Surfaces** covers the name and both parts of the landing text in
  three reads. The entry re-exports the
  [shared module](../system/cfc/trusted-surfaces/mod.ts) and its transitive
  dependencies. Authorized Save also imports the shared save handler directly.
- **Authorized Save** covers five snapshot assertions and three checks after
  untrusted and trusted actions. The two tests make 30 reads and check seven
  refusals. Both buttons bind the same handler. A direct send and unsigned
  presses on either button fail policy. A signed review needs the marked button
  and matching action, surface and event integrity. The tests check the draft,
  saved value, name and rendered output across two saves.
- **Authorship Chat** covers the title, three names, three compound surface
  checks and the card channels in 33 reads. The subjects are the test principals
  for Alice, Bob and Casey. Each claim reads the stored sender's ID. Alice signs
  both messages and their displayed names and bodies in one transaction because
  projected fields carry their own labels. The runner checks the delivered
  labels. Alice verifies, Bob's claim over Alice's message fails and Casey's
  unsigned import stays unknown. A fixed `authored-by` requirement alone cannot
  sign a message.

These results exercise the native compiler and test runner. The four component
registrations accept public property bindings. The render boundary supports a
static public ceiling and public text. The tests do not establish browser
behavior, grant disclosure authority, or implement host custody publication.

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

**Wave 87b rebuilds 0 of 11 test entries** across these eight examples, the two
redactor entries and the pool policy entry. All 76 pattern steps and 27 redactor
helper expectations remain blocked.

The [compiler](../../runtime/core/compiler/src/types/exchange.rs) resolves the
exported constants, checks single ownership, and constructs a manifest for each
set. The defining module's identity covers its source and transitive imports. A
re-export keeps that identity. The compiler tests compare a nested witness
manifest with a digest from `@commonfabric/data-model` and reject invalid
declarations. This checks what the rule requires. No computation receives a
stamp from these declarations.

Each reduced `cf-row test --json` probe uses the original rule declarations and
set, named placeholder functions for the referenced exports, and one
`Confidential` field with `PolicyOf<typeof rules>`. The imported cases keep the
defining module separate. Each invocation exits 2 with `CompileFailed` and zero
tests. For example, the imported reader probe reports
``[PLAN-50] cannot install module policy `direct-release.tsx#directReleaseRules`: kernel lacks module-policy exchange``.
The table gives the location in `probe.tsx` and the exact defining pair in that
diagnostic. The [original tests](../../patterns/examples/cfc-exchange-rules/)
remain the acceptance criteria.

| Original test stem    | Steps | Location | Defining pair                           | Required behavior                                                                               |
| --------------------- | ----: | -------- | --------------------------------------- | ----------------------------------------------------------------------------------------------- |
| `direct-release`      |     2 | 16:76    | `probe.tsx#directReleaseRules`          | Add the reader alternative only with role evidence for the owning space.                        |
| `imported-policy`     |     2 | 3:76     | `direct-release.tsx#directReleaseRules` | Retain the defining module and bind the owning space.                                           |
| `blessed-object`      |     3 | 20:76    | `probe.tsx#countRules`                  | Release the object and counts from `countBallot` and refuse hand counts.                        |
| `blessed-computation` |     4 | 20:76    | `probe.tsx#ballotRules`                 | Release `tallyBallot` and refuse the other function and raw note.                               |
| `derived-release`     |     6 | 3:76     | `blessed-computation.tsx#ballotRules`   | Retain release through derivation and refuse a mix with private input.                          |
| `custody-projector`   |     8 | 20:76    | `probe.tsx#custodyRules`                | Preserve projector-only release, proposal, incomplete seats and malformed or conflicting terms. |
| `custody-answer-room` |     9 | 31:76    | `probe.tsx#custodyRules`                | Require the seal witness, seal-only release, write-once terms and a host-published answer.      |
| `witnessed-chain`     |     8 | 38:76    | `probe.tsx#ballotRules`                 | Require submit → commit → tally. Refuse relay, appended vote, forged list and planted brief.    |

The [portable atom registry](../../runtime/core/ir/src/plan/policy.rs) and
[kernel labels](../../runtime/core/kernel/src/lib.rs) lack a module policy
reference and verified transformation witnesses. The kernel's
[`ExchangeUnit`](../../runtime/core/kernel/src/factored.rs) combines three
confidentiality expressions. It cannot match an access-specific role against a
policy subject or verify the writers of all confidential inputs.
[LABEL-67](../../docs/specs/compiled-row-runtime/08-labels-and-policy.md#the-kernel)
reserves exchange decisions for the kernel. Emission therefore stops before
creating a store. The tests do not exercise runtime approval or refusal of
relays, forged lists, planted inputs, hand counts, raw prompts or custody
publication.

## Remaining blockers

1. **Represented profiles** (Group Chat). The
   [profile policy](../../patterns/examples/cfc-group-chat-demo/trusted.tsx)
   requires the current principal's representation on a record. The
   [executor](../../runtime/core/exec/src/runtime/machine/state.rs) accepts a
   matching principal or an already represented row reference. A signed save of
   the record fails. Dropping the requirement makes the reduced probe pass but
   loses the guarantee. Preserve the profile, roster changes, admin revocation,
   imported claims and ordering together.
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
4. **Trusted rendering and publication**. The two galleries require the original
   prompt-influence source resources and real label rendering. Keep all 16
   worked examples and the 52 examples in the trusted component catalogs,
   including decoys and their order. Render Policy needs the original health
   resource and authorized reveal and conceal. The custody answer room needs a
   seal witness and projector-only release.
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

## Reproduction

From the repository root, build the native CLI and run all native tests with the
default seed of zero. The four CFC suites also pass with seed 85. Wave 87b
rechecks the three exchange targets. Other blocked rows retain the Wave 85a and
85c diagnostics. Reduced probes establish individual blockers only. No partial
suite or probe contributes to the totals.

```sh
(cd runtime/core && cargo build -p commonfabric-core-cf-row)
CF_ROW_BIN=runtime/core/target/debug/cf-row
"$CF_ROW_BIN" test --seed 85 patterns-row/examples/cfc-*/*.test.tsx
find patterns-row -type f \( -name '*.test.ts' -o -name '*.test.tsx' \) -print0 |
  xargs -0 "$CF_ROW_BIN" test --json
```
