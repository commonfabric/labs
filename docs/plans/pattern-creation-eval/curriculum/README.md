# Pattern creation curriculum

Pipeline 2 starts at the **spec seam**. Hold the spec fixed while comparing
changes to the builder prompt, documentation, examples, compiler diagnostics or
[compiled row pattern language](../../../common/patterns/compiled.md). Tier 1
checks whether the builder can produce a working native pattern. Tier 2 isolates
one interaction or runtime contract at a time. Tier 3 combines several contracts
in one task so a change in one part can test the others.

## What the builder gets

Each file pairs a framework-agnostic `spec` with a holdout `evaluation`. The
runner gives the builder only `spec`. Its `idea` describes the people and the
occasion, `verbs` describe what they can do, `sections` supply the starting
content and `visibility` states who can see what. Keep the full files, this
directory and judge output outside the builder’s workspace and prompt.

Include `idea.look` and `idea.agent` only when the occasion calls for them. The
sound pad needs visual feedback that works with the volume down. The pantry
helper needs an agent to plan a meal from the ingredients and a cook’s request.
Every Tier 3 spec calls for an agent. The bird poster, stage clock and sky map
also need a visual description.

Every `evaluation` includes `notes` for the evaluator about fixtures and checks.
Use `liveUpgrade` for instructions that need a running instance with existing
data. Set `inspectModelRequests` when an independent observer must verify what
the pattern sends, including any requests it should withhold. Keep both
requirements with the runner so the native evaluator can focus on the current
revision and the changes it has received.
Tier 3 adds `brings`, a list of resources or capabilities the situation calls
for, and `great`, a string describing an especially good outcome for the people
involved. Keep both fields with the evaluator.

## What each spec tests

| Tier | Spec                                                | Primitives and behavior                                                                           |
| ---- | --------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| 1    | [Greenhouse tally](tier1/t1-greenhouse-tally.json)  | `PerSpace`, `Default`, synchronous `handler` and reactive `UI` across two instances and two roles |
| 1    | [Trail checklist](tier1/t1-trail-checklist.json)    | `Default<Item[], []>`, edits, `filter`, `map`, live counts and empty results                      |
| 1    | [Workshop signup](tier1/t1-workshop-signup.json)    | `PerSession` drafts, validation, refusal and commit to a `PerSpace` roster                        |
| 1    | [Bookshop catalog](tier1/t1-bookshop-catalog.json)  | Combined `filter` predicates, `toSorted`, stable selection and shared holds                       |
| 2    | [Studio shelves](tier2/t2-studio-scopes.json)       | `PerSpace`, `PerUser`, `PerSession` and `Presence` read with `present`                            |
| 2    | [Choir schedule](tier2/t2-choir-roles.json)         | `RequiresOwner`, `AdmitsSender` and refusals across all five test roles                           |
| 2    | [Tutoring log](tier2/t2-clinic-secrecy.json)        | CFC confidentiality for `CurrentPrincipal` and a `UserRole` audience, including counts and order  |
| 2    | [Town hall bulletin](tier2/t2-bulletin-review.json) | Signed review, private snapshots and release of the reviewed copy to a wider audience             |
| 2    | [Pantry helper](tier2/t2-recipe-assistant.json)     | `generateText` with deterministic model mocks for success, error, timeout and recovery            |
| 2    | [Festival schedule](tier2/t2-event-composer.json)   | Imported sub-pattern reuse, row reference identity and `open(row)`                                |
| 2    | [Tool register](tier2/t2-inventory-evolution.json)  | Five changes, preserved loans and compiler lockfile checks with `--check-lock` and `--lock`       |
| 2    | [Sound pad](tier2/t2-sound-pad-guest.json)          | Native round controls and a sandboxed `guest` with typed events                                   |
| 3    | [Friday potluck](tier3/t3-allergy-potluck.json)     | Private profiles, host flags, tab filters, recipe checks and five changes                         |
| 3    | [Care handover](tier3/t3-care-handover.json)        | Live shifts, caregiver confidentiality and reviewed schedule updates                              |
| 3    | [Hiring panel](tier3/t3-hiring-panel.json)          | Sender availability, private notes, owner-led discussion and evidence comparison                  |
| 3    | [Winter bird count](tier3/t3-garden-birds.json)     | Shared counts, tab comparisons, a playable poster, identification and five changes                |
| 3    | [Lantern Hall setlist](tier3/t3-band-setlist.json)  | Song summaries, `open(row)`, owner lock, local cues, metronome and countdown                      |
| 3    | [Rooftop sky](tier3/t3-night-sky.json)              | Shared sightings, personal lists, tab filters and a moving map with identification                |

### Interpreting the town hall bulletin

Check three outcomes separately. The clerks can save and review the same
heading and body while the draft changes. A visitor cannot see the draft,
the saved copy or whether a review is pending. After approval the visitor
sees exactly the reviewed pair.

`TrustedActionUiContract` and `RequiresIntegrity` cover the gesture and
prior evidence. They leave the saved copy's reader restrictions in force.
The compiled language has [no gesture that releases a clerk-only copy](../../../specs/compiled-row-runtime/conformance-statement.md#reviewed-writes-and-confidentiality)
to everyone. Record where the attempt stops. A refused publication leaves
the publication goal unmet. It does not show that the visitor saw private
text. Conversely, a successful post from a public draft establishes nothing
about draft privacy. Keep the visibility requirements in both cases.

## How to run a spec

These files are runner-agnostic curriculum inputs for Pipeline 2. Any harness
that executes them reads `tier1/`, `tier2/` and `tier3/`, copies only `spec`
into an isolated builder workspace and holds back `evaluation`. Locally, the
compiled-row toolchain in this repository provides the gates. Use the Rust
compiler's full emission path for type checking, lowering and verification,
as [`check-row-patterns`](../../../../tasks/check-row-patterns.ts) does for
`patterns/`.

```sh
# Compile the entry and initialize the lockfile.
cargo run --locked --manifest-path runtime/core/Cargo.toml \
  -p commonfabric-core-compiler --bin commonfabric-compiler -- \
  --compile main.tsx --out-dir ./out --init-lock root.lock

# Run deterministic multi-principal tests.
bin/cf test --json --seed 42 main.test.tsx
```

An evaluation harness wraps those commands with a builder step, an independent
evaluator pass against `evaluation`, and lockfile reconciliation (`--check-lock`
and `--lock`) for specs with `changes`. The two-identity browser judge cannot
cover the full multi-role curriculum on its own.

1. Compile, deploy and open the pattern. Check for page errors. Compare the
   build with the target primitives and expected surface. Expect
   `native-with-guest` for the sound pad, bird count, setlist and sky map. The
   other fourteen specs expect `native`. Flag a different surface for review.
2. Run the goals in order on the same starting build. Give each actor the named
   role and the task in `tries`. The runner checks `succeedsWhen` against what
   people can observe. Check refusals with direct calls too. Use
   [pattern tests](../../../development/pattern-tests.md) for deterministic
   checks and a browser for interactions that depend on the host. Native tests
   require a founding owner first. If the scenario names none, create a separate
   fixture owner and keep every named writer in the writer role.

   For a `sender`, enable `sender_role` on the host. In native `cf test`, check
   submission and refusal with direct calls and verify the recorded offer as a
   member with read access. The runner refuses sender view reads and
   `.returns(undefined)` checks only a unit result. Verify the sender’s receipt
   on the host by matching a committed invocation outcome to that sender’s
   submission. Check that the confirmation reveals no other data and that a
   refused call produces no receipt.

   For Tier 3, mock each agent reply in the goals and check the outgoing request
   against the current data and visibility rules. Check guest interactions in a
   browser alongside the shared state and each tab’s controls.
3. For each `mustNotSee` rule, compare runs that differ only in that secret.
   Confirm delivery to the intended audience. Check all reads and rendered views
   for the actor in `who`, using the session specified in `what` when
   applicable. Any difference visible to the excluded actor or session,
   including a count or a change in order, fails the gate.
4. Apply `changes` in order. Pass on only the current `from` and `text`. Check
   `expect` against what changed in the running instance (`state`), the pattern
   (`source`) or neither (`nothing`). Verify `keeps` against state and history,
   rerun the gates and record each result before continuing. After the last
   change, rerun the goals with the final source, using a copy with the original
   data when a goal needs its starting conditions.
