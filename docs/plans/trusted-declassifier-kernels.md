# Trusted declassifier kernels on the compiled row runtime

Status: a proposal for Berni's review. Nothing here is built and nothing in it
is ruled. Spec citations are to `commonfabric/specs` `cfc/` on `main`. "The
10-07 record" is `cfc/proposals/owner-trusted-declassifiers.md` on the specs
branch `alex/owner-trusted-declassifiers`, which records the CFC owner's
answers of 2026-10-07 and is not merged.

## Why

A pattern sometimes needs to release something computed from data that nobody
may read. Two cases drive this plan.

- **A threshold over many people's rows.** Each person files a signal about a
  shared entry. Nobody, the space's owners included, reads a signal. Whether
  three or more distinct people have filed one is released.
- **A release to a chosen audience.** A person's data is sealed, and one
  function releases a reduced form of it to an audience the person controls.

The CFC owner's description of this shape is "I trust this pattern to behave
correctly; this pattern can declassify this data to this user." A pattern
declares an exchange rule guarded by `TransformedBy` of one exported function,
called the _kernel_ here. Data sealed under that policy leaves only as that
function's output.

The compiled language accepts the declaration
([module exchange declarations](../../runtime/core/compiler/README.md#module-exchange-declarations)),
and the engine mints the witness and applies the rule for an endorsed
operation. A kernel still releases nothing from a pattern, for a reason that
is separate from who trusts it: the executor checks clearance at a stored
read and tracks the read's effect on control and work, and a later call
cannot authorize that read or erase those dependencies. The sealed rows are
refused before the kernel runs.

This plan is about that second problem: what happens inside a kernel. It
states the smallest exception that would let the two cases run, where the
exception stops, and what each part gives away. It is written to be corrected.

## What this plan assumes about trust

Which kernels a person trusts, and on whose word, is not designed here. The
plan assumes the host is told, by configuration, a list of kernels it may
endorse, each named by its executable's plan hash and its operation's
measurement, which is what
[`endorse_operations`](../../runtime/core/verify/src/plan.rs) already takes.
The statement behind an entry is "this kernel may release data sealed under
its own policy". How that list comes to exist, per person or per deployment,
with what signatures and what delegation, is left to the design of CFC §4.8
trust on this runtime.

A test names the kernels it endorses in the test itself. There is no switch
that endorses everything.

## What stays as it is

- A kernel is one exported, effect-free function of the module that declares
  the policy, taking immutable arguments with no aliases.
- A kernel rewrites only its own policy's clause (CFC §5.3.2). Every other
  clause on its inputs is on its output.
- A kernel does not clear its caller. The caller's control label is joined
  onto the kernel's result, and the caller's own work stays labeled by what
  the caller read.
- Outside a kernel's call, a stored read is checked against the session's
  clearance, as today.
- The rule forms are the two that compile: drop the policy's alternative, or
  add the custody seal.

## The proposal: a kernel's call is a sealed region

Today the call
`count: tally(s.votes)` fails in the view, at the read of `s.votes`, before
`tally` is entered. The proposal is that an endorsed kernel's call, together
with the reads that feed it, forms a region with three rules of its own. The
region begins at the reads and ends when the call returns.

### 1. What a kernel may read

**Inside the region, a stored read is admitted if the session could read this
kernel's transformation of that value.**

The executor already computes that label for a kernel's result: it stamps
`TransformedBy` of the operation over the input and applies the policy's
rules ([`transformed`](../../runtime/core/kernel/src/dictionary.rs)). The
proposal asks the same question at the read, of the one value being read. If
the rule would release the kernel's output over that value to this session,
the kernel may read it. If any other clause would still refuse the session,
the read is refused as it is now.

This is narrower than "the kernel may read anything sealed under its policy".

- A rule with an `inputWitness` requirement admits only values that carry the
  witness.
- A value with a second clause the session does not satisfy, such as a role,
  is refused. In the audience case that is the whole mechanism: the data
  carries the policy's clause and the audience's clause, the kernel removes
  the first, and a session outside the audience is refused at the read.
- A value sealed under another policy is refused.

It is CFC §5.3's evaluation of exchange "when a value is observed into a
computation", with the observing computation's identity as the evidence.
Whether that reading of §5.3 is right is [question 1](#for-berni).

### 2. What a kernel is given

**A sealed argument of a kernel is a stored field, passed whole, and the
verifier checks this at every call site.**

A rule that names only the kernel releases whatever the kernel is fed. If a
caller could build the argument, it could pass one person's row, or a
stand-in array derived from one victim's value, and read a bit of it from the
result. The region rule above would not prevent that by itself, because a
derived value keeps its policy clause.

So the reads that begin the region are restricted. For each call of a kernel,
the [plan verifier](../../runtime/core/verify/src/plan.rs) classifies each
argument as one of:

- a direct read of a stored field, with nothing between the read and the
  call; or
- a value the caller computed, which is passed as an ordinary argument.

Only the first kind is read inside the region. A computed value was read by
the caller, under the caller's clearance, so a sealed value never reaches a
kernel through one. The verifier already classifies handlers by the shape of
their operations in this way, for example to decide that a field is supplied
by a text control.

A kernel may take public arguments, such as the entry whose signals it
counts. What each one selects is part of what is reviewed.

This gives the input integrity that specs#51 and
[argument input requirements](cfc-argument-input-requirements.md) ask for, in
the one form a static plan can check: the kernel saw the field, not a value
somebody made. It does not say who wrote the field. That is the field's own
write restriction, as today, and a kernel that counts distinct people depends
on the field accepting writes from one handler that records the sender.

### 3. What leaves the region

**The control and work labels accumulated inside the region are exchanged
with the result. What remains joins the caller's.**

Today a read joins the machine's one control label and its one work label,
and neither is ever narrowed. A kernel that branches on a sealed value, as
any threshold does, leaves the sealed label on both, and the caller's result
and the run's work are refused.

Inside the region the executor keeps a control label and a work label for the
region alone. When the call returns:

1. the region's control label is joined onto the result, since the result
   depends on every branch the kernel took;
2. the result is stamped and exchanged, as today;
3. the region's work label is stamped and exchanged in the same way;
4. the caller's control label is restored and joined onto the result, as
   today, and the exchanged work label is joined onto the run's.

A kernel has no effects, so its result and its work are the only things its
internal control flow can influence.

Step 3 is the part that gives something away. It releases how much work the
kernel did, to whoever the result is released to. For a threshold, the number
of rows is the secret below the floor, and reading _n_ rows costs _n_. The
choices are these.

- **Release the work with the result**, and require of a reviewed kernel that
  its work depends only on public values and its result. That is not
  achievable for a count over a sealed set.
- **Charge a kernel a fixed amount**, set by its declaration and independent
  of its input, drawn from its own grant and not from what the caller has
  left. Its work label is then public. A kernel that would exceed the amount
  returns its declared void value.
- **Leave the work sealed**, so the run's work label keeps the policy clause.
  Whether a view whose work is sealed and whose result is not can be
  delivered is a question about the work label's purpose.

The plan recommends the fixed charge. Which is right is
[question 3](#for-berni), and it is the question on which the threshold case
depends most.

### Existence and order

A set of rows also reveals how many rows there are and in what order they
arrived. Under this proposal a sealed set is one stored field whose value is
the collection, so its length and order are inside the sealed value and are
read only in the region. A relation whose rows are sealed individually would
need its existence and order labels sealed under the same policy and admitted
by rule 1; that is not proposed here.

## What each case looks like

**The threshold.** A field holds the signals, sealed under the policy alone,
and accepts writes from one handler that appends the sender and the entry. A
writer appends without reading. The view calls the kernel on the field. The
kernel returns a void value below three distinct senders for the entry, and a
bucket at or above it. Every reader of the space sees the result; nobody
reads the field.

**The audience.** A field holds the data under two clauses: the policy, and a
role the owner grants. The view calls the kernel on the field. A session with
the role passes rule 1 and sees the reduced value. A session without it is
refused at the read. Nobody reads the field directly, the owner included. An
owner who should read their own data keeps it in a second field of their own;
a rule that adds an alternative for the owner is outside the two forms that
compile.

## What this does not protect

These hold whatever is ruled, and a pattern that uses a kernel says so to the
people whose data it holds.

- **Whoever controls membership defeats a floor.** Two planted senders make a
  threshold of three fire exactly when one real person files. A floor protects
  members from one another and from readers. It does not protect them from a
  space's owner.
- **A result that changes names the change.** A reader who sees the released
  value move when a write lands learns what that write did. A kernel returns
  coarse values, and a pattern that needs more separation releases on a
  schedule through a handler. A fixed threshold is used, as the 10-07 record
  has it.
- **Two kernels over one set can be combined.** The recombination of CFC
  §14.3.2 applies. A policy's rule set names one kernel.
- **Wall-clock time** is outside the work label, as it is for every other
  computation.

## What a reviewer of a kernel checks

Because trust is assumed, this is the content of that assumption: what the
statement "this kernel may release" has to mean for the rules above to be
safe.

1. The policy's rule set contains only rules guarded by this kernel.
2. The kernel is total and deterministic: no failure that depends on its
   input, and no dependence on order or time.
3. It returns one value from a small closed set, the same for every viewer.
4. What each public argument selects, and that no sequence of calls with
   different arguments reveals more than the policy intends.
5. It enforces its own floor, and counts distinct senders, not rows.
6. Every field in the executable sealed under the policy is one it is meant
   to release, and each accepts writes only from the handlers the kernel's
   counting assumes.
7. The fixed work it declares is enough for the sizes it is meant to handle.

The measurement covers the kernel's own compiled body. Functions it calls are
pinned by the plan hash, so the review covers its call graph in that
executable.

## Classification

Under [the correspondence procedure](../development/cfc-spec-correspondence.md)
each of the three rules changes what CFC decides and is a semantic gap. Each
goes to `commonfabric/specs` as a ruling, with its proof, before code. This
plan is the material for those rulings. It states no rule with MUST force of
its own.

| Item | Kind |
| --- | --- |
| Supplying measurements from configuration; naming them in a test | Host arrangement |
| Rule 1, a read admitted by the kernel's own rule | Ruling |
| Rule 2, the verifier's classification of a kernel's arguments | Ruling, then a verifier check |
| Rule 3, region-scoped control and work, and the fixed charge | Ruling |

## Acceptance

Each is a `cf test` from pattern source, with the kernel named in the test.

- Threshold: three writers append; a reader sees the bucket; with two, the
  void value. No principal, the owner included, reads the field or its length.
- Audience: a session with the role sees the reduced value; one without is
  refused; neither reads the field.
- A view that passes the kernel a filtered, mapped or sliced form of the field
  is refused.
- A view that calls the kernel under control flow that depends on a sealed
  value releases nothing.
- A kernel that reads a value sealed under another policy is refused.
- The same tests with the kernel not named: every release refused, as today.

## For Berni

1. Is a read inside an endorsed kernel's call, admitted when the kernel's own
   rule would release its output over that value to the session, an
   acceptable exception to clearance at a stored read? Is it the observation
   case of CFC §5.3, or something new?
2. Is a verifier check that a kernel's sealed arguments are stored fields
   passed whole the right form of input integrity for this runtime, or should
   the engine mint a witness the rule names?
3. For the work a kernel does over sealed input: a fixed charge, release with
   the result, or left sealed?
4. May the control label accumulated inside the call be exchanged with the
   result, given that the kernel has no effects?
5. Is a sealed set held as one field's value the right shape, or should
   individually sealed rows, with sealed existence and order, be supported?
