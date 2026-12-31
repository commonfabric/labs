# A poll shows its total, and nobody reads a vote

A pattern keeps values that no person may read, and names a function whose
results may be shown: a total of votes, a summary of private notes, "three of
you are free on Tuesday". CFC §5.3.5 states what such an approval covers. The
engine has most of the parts and does not connect them, so no approved function
releases anything from stored data. This plan says what is missing. It concerns
statement 5 of the guide in its second form, a rule in the value's own label.
Two questions are the owner's to answer first, and nothing is built before
that.

**Proposed. The owner has decided only the rulings cited below. The two
questions under "Specification" come before any code.**

**Decided by the owner**

- An approval covers what the approved operation itself read, its arguments and
  the payload of its event included. It does not cover what caused the operation
  to run, what its caller observed before, or where the result is stored (CFC
  §5.3.5, and the two groups of §8.9.2).
- A runtime that cannot tell to which group a read belongs puts it in the
  context (§8.9.2).
- A policy's author approves a function only if its result may be shown for
  every input that the app can choose, or requires evidence about the input as
  well (§5.3.5).

**Assumes**

- Something outside the pattern says which functions of which executable are
  approved, and reaches `InstalledPlan::endorse_operations`. Who says so on a
  server, and on whose behalf, is the owner's design and not part of this plan.
  If that design keys approvals differently from a plan hash and a measurement
  of the function, change 3 follows it and changes 1 and 2 stay.

## Today

Paths are relative to `runtime/core/`. Run on `97b0dba7b1` with a `cf` built
from it: the poll of §5.3.5 as a pattern, with the notes labeled by the module
policy alone and a rule that releases the results of one export.

| The pattern | What happens | Why |
| --- | --- | --- |
| A view shows `summarize(s.notes)` | `query refused: Refused` | The view reads the notes for the viewer, who may not read them |
| A handler stores `summarize(s.notes)` in a public field | The event is not carried out, and its outcome is `Undisclosed` | The handler's read is refused where it is made |
| The exported handler is itself the approved operation and reads the notes | The same | The same |

| Part | Where | State |
| --- | --- | --- |
| A rule that asks for `TransformedBy`, optionally with evidence about the inputs | `compiler/src/types/exchange.rs`, `kernel/src/decisions/exchange.rs` | Built. It compiles with the notice of LANG-27 |
| The measurement of one function of one executable | `ir/src/plan/codec.rs` (`transformation_binding`), `verify/src/plan.rs` (`endorse_operations`) | Built. Only tests call it |
| The claim and its release on an exact result | `kernel/src/dictionary.rs` (`stamp`, `transformed`) | Built |
| An approved function that reads only its arguments | `exec/src/runtime/machine.rs` (`nested_call`) | Built. A caller that read the argument from the store has put that read into the control label, which the result takes again |
| An approved handler that records what it read and stamps what it writes | `machine.rs` (`handler_inputs`), `machine/state.rs` (`stamp_field`) | Built |
| The claim of an approved handler covers only its own reads | `machine/state.rs` (`use_label`, and the order of `join_write` and `stamp_field` at commit) | **Wrong, and unreachable today.** `handler_inputs` also records the reads of `check_event`, of the sender's role and of existence, and the claim is put on a label that already holds the control label. `nested_call` has the right order |
| Telling an approved handler's own reads from its context | `use_label`; `observe` in `exec/src/eval/query.rs` for a scan | **Missing.** Every read is tested against the sender's access where it is made, and joins the one control label of the run |
| Admitting the event | `exec/src/cfc/mod.rs` (`event_admitted`), `runtime/invocation.rs` | The event commits only if the sender may read the work label, which holds every read |
| The reference engine | `reference/src/plan_exec/` | It has no approval at all: no claim, no record of reads |
| A source of approvals | `server/`, `cf/` | **Missing**, and stated so in LANG-27 and `compiler/README.md` |

So the engine treats every read as context. §8.9.2 allows that for a runtime
that cannot tell the groups apart, and it is why the rule never applies. For an
approved handler the engine can tell them apart: the handler is the operation,
what its own body reads from the store is its own, and the event, the sender's
role, the instance and whatever decided that it runs are its context.

`tasks/spec-snapshot.json` pins specs `4ecdc674`, which is older than §5.3.5.

## Target

An approved operation is an exported handler. It reads the private values
itself and writes the result:

```text
export const vote = handler<{ entry: string }, Poll>(({ entry }, s) => {
  s.votes.push({ entry });
  s.total = s.votes.length;
});
```

The run of an approved entry handler keeps two control labels in place of one,
as `FlowPath` of §8.9.2 does.

- **Own reads** are the stored reads that the body of the handler makes, by
  every path that reads (LABEL-72), and the payload. They are not tested
  against the sender's access where they are made.
- **Context** is everything else: the checks of the event, the sender's role,
  the existence of the instance, the place of each write, and a read that
  decided whether the handler runs. A read of the context is tested as today.
- **At each write**, the label is built in the order of `ownLabel`: the value's
  label, then the own reads, then the claim and the rules of the policy, then
  the context, to which no claim applies. A clause of an own read that no rule
  releases stays on the value, and the write is refused if the field's readers
  may not read it. One claim covers all own reads together, so a rule that asks
  for evidence about every input is not satisfied by one of them.
- **Only the handler's own body** is the operation, because the measurement
  covers only that. A read, a write, a send or a call made by a function that
  it calls belongs to the context until the measurement covers that function.
- **The outcome** follows the first question below: whether the event commits
  when the sender may not read what the handler read, and what the sender is
  told.
- **Callers.** A handler that is not approved, and a view, gain nothing. A value
  that they choose through a private read keeps that read's clause and loses the
  claim, as `passed_on` does today (§5.3.5, rule 2).
- **Both engines** decide alike, so the reference engine gains the claim too.

## Changes

None of these starts before the owner has answered both questions. The sizes
are rough: change 2 touches the central state of the executor.

| Change | Needs | Size | Stored data | Tests | Open pages |
| --- | --- | --- | --- | --- | --- |
| 1. The specification says what an approval covers of a run | both answers, as a pull request in `commonfabric/specs` | specs | nothing | Lean | nothing |
| 2. Two control labels for an approved handler | 1, and the pin at or after it | +700 −100, both engines | nothing | `exec/tests/execution.rs`, the reference engine's pairs | nothing |
| 3. `cf test` approves what a test names | 2 | +200 | nothing | `cf/tests/pattern_test.rs`, one example under `patterns/examples/` | nothing |

1. **The specification says what an approval covers of a run.** The two
   answers, with prose, pseudocode and Lean, as
   `docs/development/cfc-spec-correspondence.md` asks for a semantic gap. Then
   LABEL-33 and LABEL-34 in
   `docs/specs/compiled-row-runtime/08-labels-and-policy.md` say what the sender
   of such an event is told. _A person notices:_ nothing.
2. **Two control labels for an approved handler**, as under "Target", and the
   order of claim and context at commit corrected. _Tests:_ the poll of §5.3.5
   as a plan. With the approval the handler stores the summary in a public
   field; without it, or with an approval for another plan hash, the event is
   refused as today. Each of these keeps its clause: a field with a second
   clause that no rule releases, a private role, a private instance, a
   reference from a private list, a read made by a called function. A rule that
   asks for evidence about every input, with evidence on one of two. A failed
   assertion over the votes, for what the sender is told. A second, unapproved
   handler that picks a summary through Bob's vote stores a private value. The
   counterexamples of `CarryExamples.lean` as kernel samples. _A person
   notices:_ nothing, since no server approves a function.
3. **`cf test` approves what a test names.** A test states which exports of the
   pattern it treats as approved, and the runner passes their measurements to
   `endorse_operations`. A test that names none behaves as today. The notice of
   LANG-27 keeps its text for servers. _Tests:_ a poll whose members add votes
   that they cannot read back, and whose total everybody sees; the same test
   without the approval fails. _A person notices:_ an author can write and test
   such a pattern.

## Later

- **A server approves functions.** This is the assumption above. Plan 11 has
  the operator name no plan and no control, so a setting of the deployment is
  at most a stopgap, and the owner decides whether there is one.
- **An approved function in a view**, such as `total: tally(s.votes)`. The
  argument is an own read by §5.3.5, but the view reads it for the viewer before
  the call, and views have a second evaluator (`exec/src/eval/query.rs`). It
  needs the engine to know that a read is made only to be an argument.
- **Large inputs.** A read of more than `MAX_ELEMENTS` rows fails the event,
  and the failure depends on a private count.

## Stored data and running clients

Nothing changes in stored rows or on the wire. A value that an approved handler
wrote carries its claim already.

## Cost

A second control label in the run of an approved handler, and one claim for
each of its writes. No other run changes.

## Risks

| Risk | How a reviewer notices |
| --- | --- |
| A read that belongs to the context is taken as an own read | The tests of change 2 with a private role, a private instance, a reference from a private list and a called function: each keeps its clause |
| A sender chooses payloads and reads the votes from which of them fail | The test of change 2 with a failed assertion, under whichever answer the first question gets |
| An approved handler shows more than its author meant, by a fault, a branch or a count | This is what the approval says (§5.3.5, guidance to authors). `docs/common/` says so where it documents the rule, with the poll as the example |
| A member votes many times, or the total before and after one vote gives the vote away | The same: the function is approved for every input. The example limits a member to one row and says what the total reveals |
| The measurement, the plan hash and the policy digest are SHA-256 | Below the baseline of CNSA 2.0, and unchanged by this plan. It is a gap to close with the hashes of the plan format, not here |

## Specification

§5.3.5 and §8.9.2 state the two groups and the order in which a claim and the
context join a result. They do not state the two things below, so change 1 is a
semantic gap and goes through `commonfabric/specs` first.

**Question for CFC: the outcome.** A member presses "Vote" on a poll whose votes
nobody may read.

1. The press is carried out, and the member sees "Something went wrong" if the
   handler fails, as for any other press. Then an approval also covers whether
   and how the operation ended and how much work it did, and a member who
   chooses what they send can learn about the votes from which presses fail.
2. The press is carried out, and the member is told nothing either way. Then
   every such pattern needs a public field that says the vote was counted, and
   the engine has to commit an event whose outcome its sender may not learn,
   which it does not do today.

§5.3.5 names what the operation read and its result, and not its outcome. The
plan assumes 2.

**Question for CFC: who may start it.** Statement 5 says that a release lifts
only the limits that this person may lift, and that nothing a handler computes
changes the audience. The poll of §5.3.5 labels its notes `[Policy(P)]` and
nothing else, so no person may read them, and the app still calls `summarize`.

1. Any member who may send the event gets the total, also of votes that they
   may not read. The rule in the votes' own label is what lifts the limit, and
   the member only starts the function.
2. A member gets a total only of what they could read anyway. Then a poll with
   secret votes cannot be written, and this plan is dropped.

The plan assumes 1.
