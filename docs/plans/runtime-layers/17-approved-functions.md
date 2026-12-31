# A group sees the total, and nobody sees who voted for what

Ana votes. Nobody else can read Ana's vote. Everybody in the group sees the
total as soon as enough people have voted, and "No total yet" until then. The
author of the poll declares this release, and the function that counts is the
evidence for it (statement 3 of the guide).

**Assumes:**

- Decided by the owner: whoever votes releases the vote to a policy, and the
  policy releases what one function returns. The field that stores the vote
  declares the policy. The function checks whether there are enough votes.
- Decided by the owner: the release covers the whole result, also the answer
  that there is no total yet. That answer depends on the votes too, so nobody
  could see it without a release.
- Decided by the owner: no setting lists approved functions. The label of the
  votes names the policy, and the policy names the function. For now the runtime
  vouches for every function that it compiled.
- Decided by the owner: the first version does not hide what somebody learns by
  comparing two totals ([Later](#later)).
- CFC §5.3.5: the evidence covers everything that the function read, its
  arguments included. It does not cover what caused the function to run, or what
  its caller had read.

## Today

The language has the declaration, and the compiler accepts it:

```tsx
// Shown as a compiled pattern.
import {
  type Confidential,
  exchangeRule,
  exchangeRules,
  type PolicyOf,
  THIS_POLICY,
} from "@commonfabric/pattern-language";

/** Counts "yes". Gives nothing until three people have voted. */
export const tally = (votes: readonly boolean[]): number | undefined =>
  votes.length < 3 ? undefined : votes.filter((yes) => yes).length;

export const releaseTally = exchangeRule({
  appliesTo: THIS_POLICY,
  pre: {
    integrity: [{
      type: "https://commonfabric.org/cfc/atom/TransformedBy",
      identity: {
        kind: "verified",
        moduleIdentity: THIS_POLICY.moduleIdentity,
        symbol: "tally",
      },
    }],
  },
  post: { dropClause: true },
});
export const pollRules = exchangeRules([releaseTally]);
export type Vote = Confidential<boolean, readonly [PolicyOf<typeof pollRules>]>;
```

The rule never applies. Paths are in `runtime/core/`.

| What stops it                                                                                                                       | Where                                                                                           |
| ----------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| No server gives the evidence. Only tests call `endorse_operations`                                                                  | `verify/src/plan.rs`. The compiler says so in a notice (`compiler/src/types/exchange.rs`)       |
| A read of a vote is refused if the person who opened the page may not read it. Nobody may, so the function never runs to its end    | `use_label` in `exec/src/runtime/machine/state.rs`, `observe` in `exec/src/eval/query.rs`       |
| A function that reads stored rows, or is given a stored list, gets no evidence                                                      | the conditions on `effects` and `slot.mutable` in `nested_call` (`exec/src/runtime/machine.rs`) |
| What the function read stays in the branch label of the run, and `with_branch` adds it to the result again, after the evidence      | the same                                                                                        |
| Only the outer value of a result gets the evidence. Of `number \| undefined`, that is whether there is a number, and not the number | the same                                                                                        |

## Target

`plan.interface.transformations` lists the functions that a policy of the plan
names. This plan calls them approved. For a call of one:

1. The branch label and the operands of the caller are set aside. The function
   starts with empty ones.
2. A read inside it adds its label and is not refused. The helpers that it calls
   belong to it.
3. Every value in the result gets the labels of all that the function read, and
   the evidence `TransformedBy`. The rules of the policies apply to that.
4. The labels that were set aside are added to the result, and are again those
   of the run. The evidence does not cover them.

**Everywhere else a read stays as change 5 of plan 1 makes it:** a value that
this person may not read is "Not shown to you" in its place. Without a release,
they could not read anything computed from it either.

**A failure is not released.** If the function throws or reaches a limit, the
label of the failure has the policy, and the page says that something is not
shown. `fuel_label` keeps what the function read, because the cost depends on
it.

## Changes

**1. The server vouches for functions that it compiled.** If the source record
of a plan names the version of a compiler (PLAN-96), the plan is known to come
from its source. The server then passes the `transformation_binding` of each
approved function to `endorse_operations`, except for the function of a handler.
Its evidence would also cover what caused the handler to run, which CFC §5.3.5
excludes: `use_label` records every read of the run, and `commit` adds the
evidence after the labels of the whole event. For a followed release this is the
case once the server has compiled its bundle with the same result (LIFE-97). A
plan without a version, with the version `0.0.0`, or from another server gets
nothing: it could name a module that its code does not come from.
`server/src/plans/verified.rs` keeps installed plans by hash, so a plan that it
already keeps needs the evidence when the comparison ends. `cf test` compiles
from source and does the same (`workloads/src/pattern_test/setup.rs`). The
notice of the compiler goes, and so do the sentences about it in
`compiler/README.md`. _Tests:_ `server/tests/source.rs` and
`server/tests/follow_releases.rs`: a saved pattern has the evidence, also after
a restart; a followed release has it after the comparison and not before; a
release whose plan differs from its bundle never has it. _Person:_ nothing. +200
−30. Depends on nothing.

**2. An approved function may read what it counts.** Carry out the
[target](#target) in `nested_call`, `use_label` and `observe`. `principal_of` in
`kernel/src/dictionary.rs` compares the clearance too, and skips a value that
this person may not read. Inside an approved function it answers for every vote,
or no vote would have an author. So do the other comparisons with the clearance
in `machine/operations.rs`. The function may read stored rows and may be given a
stored list that its caller has not read. A function that writes, or that
changes a variable of its caller, gets no evidence, as today. If the list leaves
out rows (`AllowListingSkip`) and some are missing for this person, the read is
refused as today, because the total would be wrong. _Tests,_ in
`exec/tests/execution/provenance.rs`:

- Three people vote, and the function returns nothing for fewer than three. Each
  of them, and a reader who did not vote, sees "No total yet", then the total.
  None of them can read a vote of somebody else, also not in a page that shows
  both the list and the total.
- Two sets of votes with the same total give equal bytes to every reader.
- The function returns `number | undefined`, a record with two numbers, and a
  list. Every value in them is released.
- The page calls the function only if a private value is true, or reads a vote
  before the call and uses it afterwards. The result is not shown.
- The function throws for some votes. Nobody learns the message, or that it
  threw.
- A function with the same code that no policy names gives "Not shown to you".
- Ana votes twice, and the function counts people by `principalOf` of the vote.
  Ana counts once.

And one test in `cf test`, with a poll under `patterns/examples/` that authors
can copy (`patterns-legacy/examples/cfc-exchange-rules/blessed-computation.tsx`
has the rule). _Person:_ the first sentences of this plan. +400 −80. Depends on
1 and on change 5 of plan 1, which edits the same functions.

**3. A rule can release to the readers of the space.** `dropClause` leaves no
clause. Until change 2 of plan 2 this means the space. From then on it means
everyone, so a total can also leave the space. After evidence about a function,
`post` also accepts `addAlternatives` with the readers of the policy's space.
Today it accepts only the custody seal there (`rule` in
`compiler/src/types/exchange.rs`, `ExchangeRule::Transform` in the kernel). With
this form, a vote can have the label "Ana, or the policy", and Ana can still
read it later. `dropClause` does not release such a clause, because it releases
only the policy and not Ana (CFC §4.4.5). _Tests:_ kernel cases beside
`decisions/exchange.rs`; the poll of change 2 with votes that their authors can
read, and a member of another space who gets a copy of the total. _Person:_
their own vote is still shown to them. +250 −40. Depends on 2, and on change 2
of plan 3 for a clause with alternatives.

**4. A function can ask for the whole list.** Until this change, the page
chooses what the function counts. It can pass Ana's vote and two rows that it
made up or already knows, and a minimum of three does not help. So the parameter
of the function requires evidence that it gets a whole stored list, and says
which rules that list has to declare:

```tsx
// Shown for illustration only.
export const tally = (
  votes: RequiresIntegrity<Vote[], readonly [WholeList<typeof signal>]>,
) => /* … */;
```

`RequiresIntegrity` is the existing form for a requirement (LANG-91).
`WholeList` is a placeholder for the claim that a list is complete
(`CompleteCollection`, CFC §8.5.6). The argument meets the requirement if all of
these hold:

- It is a list that this instance stores, with every row. A list that was
  filtered, cut, sorted into a new list or put together does not count, nor does
  one from which `AllowListingSkip` left rows out for this person.
- Only `signal` writes it (`WriteAuthorizedBy`), and `signal` belongs to the
  module of the policy.
- Its label names the policy that names the function.

Nothing has to be checked for each row, because the declaration of the list
already holds for every row. `signal` stores the author of the vote, and `tally`
counts people by `principalOf`.

With any other argument the function does not run, as with an argument of the
wrong type (CFC §8.10, LABEL-93). Its result is refused, and the page says "Not
shown to you" there. So evidence for a function always means that its
requirements were met, and a rule needs no new form. The compiler reports a call
that can never meet the parameter. The verifier includes the requirement in the
`transformation_binding`. _Where:_ the types of parameters in
`compiler/src/types/`, the plan of a function in `ir/src/plan/function.rs`, and
`nested_call`. _Tests:_ in `provenance.rs`, the page passes the stored list
(released), and then each of these, for which the function does not run: the
list without one row, the list with a row that the page made, three rows of the
list, another list of the same type that a second handler also writes, a list
with the same rules in another instance. In `compiler/tests/lowering.rs`, the
message for a filtered list. _Person:_ nothing. An author can let code that
nobody has read call the function. +450 −20. Depends on 2.

## Later

- **Noise.** Somebody who watches the total sees it change when Ana votes, and
  so learns Ana's vote. Everybody can subtract their own vote. Showing the total
  only after every few votes makes this harder and does not prevent it. The
  function adds noise instead (differential privacy). For that the runtime has
  to give it a random number that stays the same while the votes stay the same.
  Otherwise the average of many page loads shows the exact total. It also needs
  a bound on how many totals are released.
- **Fewer functions.** A deployment or a person decides whose functions count,
  as for trusted controls.
- **A kept total,** such as `const total: Kept<Total> = tally(s.votes)`. The
  engine computes it once for everybody and again when the votes change, and the
  press of a voter reads no votes, so its outcome says nothing about them.
  LANG-51 asks for this form: what follows from stored data is derived, and no
  handler writes it. Until then a page computes the total when somebody opens
  it. `Kept` is specified for lists only, and only for operations that can be
  updated step by step (LANG-83), and the compiler does not produce it yet. It
  would have to accept a single value and a function that is computed again as a
  whole. A failure of the function must not refuse the press that changed the
  votes.
- **A handler as an approved function,** to store a total as it was at a moment,
  for example when a poll closes. The evidence must then cover only what the
  handler itself read, and CFC has to say what the person learns if the handler
  fails.
- **A text that is released if a check passes,** without a person who decides,
  for example to share a pattern in which a model found no personal data. The
  answer of a model says which service gave it. It does not say what the model
  was asked, or about which text. The function needs evidence of all three, and
  [Input requirements](../cfc-argument-input-requirements.md) covers only a
  part. Until then the author reads what the check found, and publishes.

## Risks

- **Before change 4, the caller chooses what the function counts.** CFC §5.3.5
  leaves this to the author of the policy, who may approve a function only if
  its result can be shown for every argument. Until change 4, whoever reviews
  the function has to review all code that calls it.
- **A minimum does not protect Ana from the other voters.** If three people vote
  and two of them compare notes, they know Ana's vote. A page can bring this
  about, also after change 4, because it says to which list `signal` writes: it
  can keep a second list and send Ana's vote there. Noise helps against both.
- **A policy that is already in use begins to work.** Its rule has had no effect
  so far. No pattern under `patterns/` has such a rule, only some under
  `patterns-legacy/`. Before change 1, list the patterns on the servers of the
  team whose policy names a function, and read each function.
- **A function that returns the votes releases them.** Nothing but the author of
  the policy prevents this.

## Check first

This plan comes from reading the code. Nothing in it was run.

1. Whether the core in the browser computes such a total itself. It has neither
   the votes nor the evidence, so it has to wait for the server.
2. Whether a page keeps the total up to date when a vote arrives that its person
   may not read.
3. Whether the run that a new vote causes counts as the function's own reading.
   CFC §8.9.2 says yes if the run reads the changed rows again.
4. Whether results that are kept for several people (`shared`,
   `verify/src/plan/repeatable.rs`) can include a total.
5. How a stored list reaches a function: as the list itself (`Slot::scan` in
   `machine.rs`) or as the result of a query. Change 4 needs to tell a whole
   list from a part in both cases.
6. What the reference interpreter (`reference/src/plan_exec/`) does. It gives no
   evidence of this kind today.
7. How the requirement of change 4 names the list. `CompleteCollection` names
   one list by reference. The function knows only what the list has to declare,
   so the comparison has to look up the declaration of the list in the claim.

## Specification

CFC has what these changes need. §8.9.3 gives every computed value this
evidence, and §5.3.5 says what it may release and that a policy can require
evidence about the input. A parameter states its requirement as §8.8 and §8.10.3
say, and a function whose input does not meet it is not run (§8.10). The
requirement is part of the source that the identity of the function names, so
the calling page cannot change it. §8.5.6 has the claim that a list is complete,
and a filtered list loses it (§8.5.5). In the runtime specification, LABEL-126
and LANG-27 say that no server gives evidence about a function, and LABEL-116
says what the evidence covers. LABEL-92 says that a value above the reader's
clearance is withheld at the read, which stays true outside an approved
function.
