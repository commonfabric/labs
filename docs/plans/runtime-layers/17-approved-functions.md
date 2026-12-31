# A poll shows its total, and nobody reads a vote

A pattern keeps values that no person may read, and names a function whose
results may be shown: a total of votes, a summary of private notes, "three of
you are free on Tuesday". CFC §5.3.5 states what such an approval covers. The
engine has most of the parts and does not connect them, so no approved function
releases anything from stored data. This plan connects them. It carries out
statement 5 of the guide for its second form, a rule in the value's own label,
and adds no rule of its own.

**Proposed. Nothing here is decided by the owner beyond the rulings it cites.**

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
| Telling an approved handler's own reads from its context | `machine/state.rs` (`use_label`) | **Missing.** Every read is tested against the sender's access and joins the one control label of the run |
| A source of approvals | `server/`, `cf/` | **Missing**, and stated so in LANG-27 and `compiler/README.md` |

So the engine treats every read as context. §8.9.2 allows that for a runtime
that cannot tell the groups apart, and it is why the rule never applies. For an
approved handler the engine can tell them apart: the handler is the operation,
what its run reads from the store is its own, and the event, the sender's role
and the instance are its context.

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

- **Own reads.** While an approved entry handler runs, the label that a stored
  read contributes to the control label, and that is tested against the
  sender's access, is the label as the handler's claim releases it:
  `transformed(label, [label], operation)`. A clause that no rule of its policy
  releases for this operation stays, and the read is refused as today.
- **Context.** The checks of the event, the sender's role, the existence of the
  instance and the place of each write are computed as today, from the stored
  labels. No claim is applied to them.
- **Work.** The work label of the run takes the stored label of every read, as
  today. So the sender of such an event is told `Undisclosed` (LABEL-33,
  LABEL-34) although the page then shows the new total. The question below
  decides whether that stays.
- **Callers.** A handler that is not approved, and a view, gain nothing. A value
  that they choose through a private read keeps that read's clause and loses the
  claim, as `passed_on` does today (§5.3.5, rule 2).
- **Both engines** decide alike. Check first whether `reference/` applies an
  approval at all; this plan has not.

## Changes

| Change | Needs | Size | Stored data | Tests | Open pages |
| --- | --- | --- | --- | --- | --- |
| 1. State the rule | the pin at or after specs `1ff59ebb` | +80 | nothing | `check-cfc-correspondence` | nothing |
| 2. An approved handler's own reads | 1 | +250 −20 | nothing | `exec/tests/execution.rs`, the reference engine's pairs | nothing |
| 3. `cf test` approves what a test names | 2 | +200 | nothing | `cf/tests/pattern_test.rs`, one example under `patterns/examples/` | nothing |

1. **State the rule.** `docs/specs/compiled-row-runtime/08-labels-and-policy.md`
   gains one requirement: for an approved entry handler, its stored reads are
   own reads and everything else is context, with §5.3.5 and §8.9.2 in the
   correspondence table. The sentence there that evidence of an approved
   operation "covers what the operation read" cites it. Roll the pin if nobody
   has. No code. _A person notices:_ nothing.
2. **An approved handler's own reads.** `use_label` takes the released label
   for the control label and the access test when `handler_inputs` is set and
   the read is made by the run of the entry handler. The work label is
   unchanged. The decision is the kernel's `transformed`; the executor adds
   none (LABEL-67). _Tests:_ the poll of §5.3.5 as a plan. With the approval the
   handler stores the summary in a public field; without it, or with an approval
   for another plan hash, the event is refused as today. A field with a second
   clause that no rule releases is still refused. A second, unapproved handler
   that picks a summary through Bob's vote stores a private value (the case
   already at "The endorsement covers the operation and not the caller's
   choice"). The counterexamples of `CarryExamples.lean` as kernel samples.
   _A person notices:_ nothing, since no server approves a function.
3. **`cf test` approves what a test names.** A test states which exports of the
   pattern it treats as approved, and the runner passes their measurements to
   `endorse_operations`. A test that names none behaves as today. The notice of
   LANG-27 keeps its text for servers. _Tests:_ a poll whose members add votes
   that they cannot read back, and whose total everybody sees; the same test
   without the approval fails with `Undisclosed`. _A person notices:_ an author
   can write and test such a pattern.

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
- **Evidence about the inputs.** The rule can require who wrote each input
  (`inputWitness`). With one claim for each read, as in change 2, check that a
  rule which asks for evidence on all inputs is not satisfied by one of them.

## Stored data and running clients

Nothing changes in stored rows or on the wire. A value that an approved handler
wrote carries its claim already.

## Cost

One more interned label for each stored read of an approved handler, and none
for any other run.

## Risks

| Risk | How a reviewer notices |
| --- | --- |
| A read that belongs to the context is taken as an own read | The tests of change 2 with a private role, a private instance and a reference from a private list: each keeps its clause |
| An approved handler shows more than its author meant, by a fault, a branch or a count | This is what the approval says (§5.3.5, guidance to authors). `docs/common/` says so where it documents the rule, with the poll as the example |
| A member votes many times, or the total before and after one vote gives the vote away | The same: the function is approved for every input. The example limits a member to one row and says what the total reveals |
| The measurement, the plan hash and the policy digest are SHA-256 | Below the baseline of CNSA 2.0, and unchanged by this plan. It is a gap to close with the hashes of the plan format, not here |

## Specification

Changes 1 and 2 are a conforming implementation of §5.3.5 and §8.9.2: they
make the engine tell apart two groups that the specification defines, where it
now uses the fallback for both. No CFC text changes.

**Question for CFC.** A member presses "Vote" on a poll whose votes nobody may
read, and the approved handler fails, for example on a division by zero.

1. The member sees "Something went wrong", as for any other press. Then an
   approval also covers whether and how the operation ended, and how much work
   it did.
2. The member sees nothing either way, as today, because the outcome depends on
   votes that they may not read. Then every such pattern needs a public field
   that says the press was counted.

§5.3.5 names what the operation read and its result, and not its outcome. This
plan builds outcome 2, which changes no requirement.

**Question for CFC.** The poll of §5.3.5 labels its notes `[Policy(P)]` and
nothing else, so no person may read them, and the app still calls `summarize`
on them. This plan reads that as: a run for a person may make an own read that
the person may not read, if the claim of the approved operation releases it. If
the owner reads it otherwise, a person sees a total only of the votes that they
could read anyway, and change 2 is not worth making.
