# Trusted declassifier kernels on the compiled row runtime

Status: a proposal. Nothing here is built and nothing in it is ruled. Each
rule it describes is a semantic gap under
[the correspondence procedure](../development/cfc-spec-correspondence.md), so
the next act is a pull request to `commonfabric/specs`, for which this plan is
the material. Spec citations are to `commonfabric/specs` `cfc/` on `main`.

## Why

A pattern sometimes needs to release something computed from data that nobody
may read. Two cases drive this plan.

- **A threshold over many people's rows.** Each person files a signal about a
  shared entry. Nobody, the space's owners included, reads a signal. Whether
  three or more distinct people have filed one is released.
- **A release to a chosen audience.** A person's data is sealed, and one
  function releases a reduced form of it to an audience the person controls.

In both, a pattern declares an exchange rule guarded by `TransformedBy` of one
exported function, called the _kernel_ here, and data sealed under that policy
leaves only as that function's output. The label shapes used below are this
plan's own.

The compiled language accepts the declaration
([module exchange declarations](../../runtime/core/compiler/README.md#module-exchange-declarations)),
and for an endorsed operation the engine mints the witness and applies the
rule. A kernel still releases nothing from a pattern, for a reason separate
from who trusts it. The executor checks clearance at a stored read and tracks
the read's effect on control and work, and a later call cannot authorize that
read or erase those dependencies. The sealed data is refused in the caller
before the kernel is entered.

This plan is about that problem: what a kernel's execution is. It proposes
one exception, says where it stops, and says what it gives away.

## What this plan assumes about trust

Which kernels a person trusts, and on whose word, is not designed here. The
plan assumes the host is told, by configuration, which operations it may
endorse, each named by its executable's plan hash together with the
operation's measurement. Both are needed: the measurement covers one
function's compiled body and names the functions it calls only by their
position in that executable
([`transformation_binding`](../../runtime/core/ir/src/plan/codec.rs)). This
is what [`endorse_operations`](../../runtime/core/verify/src/plan.rs) takes.

A test names the operations it endorses in the test itself. There is no
switch that endorses everything.

## What stays as it is

- A kernel is one exported function of the module that declares the policy.
- A kernel rewrites only its own policy's clause (CFC §5.3.2). Every other
  clause on what it read is on its output.
- Outside a kernel's call, every stored read is checked against the session's
  clearance where it happens.
- The rule form is the one that drops the policy's alternative. The form that
  adds the custody seal is not used here.
- A reader's view is evaluated exactly as today. This plan changes nothing in
  the query evaluator, the client replica, or result sharing.

## The proposal

### A kernel is a box that is checked when it returns

A kernel computes whatever it needs to over sealed data, and nothing it does
inside is checked. What it returns is checked once, against the label its
rule leaves. For that to be safe, the return value has to be the only thing
that leaves, so the constraints are all on the box's boundary: what goes in,
what comes out, and what the outside can observe of its running.

### A kernel reads for itself

A kernel takes the instance's state and public values as arguments, and reads
the sealed fields itself.

```ts
export function tally(s: PatternState<Pick<Index, "votes">>, entry: string) {
  // reads s.votes, counts distinct senders for the entry
}
```

Passing the state is not a read. No caller reads sealed data on the kernel's
behalf, so a caller has nothing to filter, slice or replace: it cannot hand
the kernel one person's row or a stand-in built from one victim's value. What
a kernel reads is fixed by its own body. The plan records each function's
reads, by relation and field
([`ReadSummary`](../../runtime/core/ir/src/plan/function.rs)), so the set is
static, visible to a reviewer, and covered by the measurement.

The executor today mints a witness only for a function with no effects at
all, reads included. This proposal admits a kernel whose only effects are
reads. Writes, creates, removes, sends, external effects and context values
such as the time stay excluded: each would leave the box before the check.

The [plan verifier](../../runtime/core/verify/src/plan.rs) checks two things
at each call of a kernel, in the way it classifies a speculative setter
today.

- The state it is given is the calling handler's own state, not a row the
  caller chose.
- The fields it reads are not scoped to a person or a session.

Every other argument is an ordinary value, read by the caller under the
caller's clearance.

### A kernel runs where its result is written

A kernel is called from a handler, and the handler writes the result to an
ordinary field whose label is what the rule leaves: public for the threshold,
the audience's clause for the audience case. Readers read that field. They
never run the kernel, and no reader's session needs an exception.

For the threshold, the handler is the one that files a signal: it adds the
sender's row and then writes the new result. For the audience case, it is the
owner's handler that updates the data.

Calling a kernel from a view, so that each reader's session runs it, is not
proposed. It would need the same exception in a second executor, a rule for
per-session admission, and an answer for work a reader observes per view.

### The one exception: the check moves to the kernel's return

**Inside a kernel's call the clearance check is deferred.** The executor
records the label of everything the kernel reads, including the declared
label, row existence and order, as it records an endorsed handler's inputs
today. The call has its own control label and its own work label. When it
returns:

1. the call's control label is joined onto the result;
2. the result is stamped with the kernel's `TransformedBy` over the recorded
   reads and exchanged, as an endorsed call's result is today;
3. the session's clearance is checked once, against that exchanged label;
4. the handler's own control label, as it stood before the call, is joined
   onto the result.

If the check fails, the event is refused as a read above clearance is refused
today. If it passes, nothing the kernel read remains on the handler's control
or work labels.

This is an exception to "a later call cannot authorize that read or erase
those dependencies", for a kernel's own reads and their dependencies only. It
is stated as an exception because that is what it is.

It has the same form as a row mode that drops withheld rows (LABEL-40): the
evaluator saves and restores its observation around what it leaves out, and
the mode is declared by a schema, permitted by policy, and audited. A kernel
is declared by the policy's rule, permitted by the host's endorsement, and
each call is recorded with the kernel, the fields read and the label
released.

### The rule names who wrote the data

A release guarded only by the kernel's identity covers whatever is in the
fields the kernel reads. It does not say who wrote them.

So a kernel's rule names an input witness: the `TransformedBy`
of the one handler that writes the sealed field. The engine already stamps an
endorsed handler's writes with that witness, and already refuses to release a
result when a planted input lacks it. The handler that seals and the kernel
that releases are endorsed together.

A kernel may take public arguments, such as the entry whose signals it
counts. It has to be safe for every value of each, because a session supplies
them. CFC §3.8.4's requirement that control be in a trusted scope applies to
the handler as written.

### Work, bounds and faults

For a threshold the number of rows is the secret below the floor, and reading
_n_ rows costs _n_. Fuel is not the only budget: allocation, call depth and
element limits are shared with the caller, and a fault names the bound it hit.

**A kernel's call runs on its own grant for every bound**, fixed by the kernel's
declaration and independent of what the handler has used. It is charged the
whole grant whatever it does. A fault inside it, of any kind, becomes the
kernel's declared void result. The call's work label is then public.

This changes LABEL-34 for a kernel's call: fuel and work are not returned to a
caller who could not read everything the run read, and here the handler's
session could not. The alternatives are to release the true work with the
result, which reveals the row count, or to leave the work sealed, which
refuses the event today. CFC §14.3.6 names run limits fixed by profile, and
not by anything the run read, as a direction.

### How sealed data is stored

The sealed data lives in a relation of its own, one row for each sender and
entry, keyed by both so that a repeated signal replaces the sender's row
without reading it.

- A writer who cannot read a prior value cannot replace it today, because
  commit joins the prior label into what the event observed. Creating a row
  is blind. An upsert keyed by the sender has to be blind too; whether it is
  needs checking against the executor.
- One row for each sender bounds what a single member can add. Without that,
  a member appends until the kernel's result or their own write fails at a
  limit, and reads the prior count from how many appends it took.
- A row's existence and order carry the policy's clause, and are read only by
  the kernel.
- A separate relation keeps the sealed label off the change triggers of the
  row that readers subscribe to. A write that leaves the result unchanged
  must send a reader nothing.

How a kernel iterates a relation larger than an array value may hold, which
is 4096 elements, is part of the engine work.

### If a kernel may not read

Should reads inside a kernel be unacceptable, the fallback keeps the kernel a
pure function of its arguments and attributes to it the caller's reads that
produce its sealed argument. The verifier then has to establish, at each call
site, that the argument is one whole stored collection with no filter, order,
limit or projection of the caller's and no other use. The deferred check and
everything after it are unchanged. This is more for the verifier to prove and
leaves the kernel's input in the caller's hands, which is why it is the
fallback.

## What each case looks like

**The threshold.** A relation holds one sealed row for each sender and entry,
written only by the filing handler, which records the sender. That handler
then calls the kernel with the entry and writes the result to a public
field. The kernel returns the void value below three distinct senders and a
bucket at or above it. Every reader of the space reads the public field;
nobody reads a row.

**The audience.** The owner's data carries two clauses: the policy, and a
role the owner grants. The owner's handler runs the kernel and writes the
reduced value to a field that carries the role's clause alone. A session with
the role reads it. Nobody reads the sealed data directly, the owner included;
an owner who should read their own data keeps a second field of their own.

## What this does not protect

A pattern that uses a kernel says these to the people whose data it holds.

- **Whoever controls membership defeats a floor.** Two planted senders make a
  threshold of three fire exactly when one real person files. A floor protects
  members from one another and from readers, not from a space's owner.
- **A result that changes names the change.** The public field moves when a
  signal crosses a bucket, and the filing that moved it is an event others can
  see. A kernel returns coarse values. A pattern that needs more separation
  releases from a scheduled handler.
- **The member who files runs the kernel.** Their session learns nothing the
  field does not show, but it is their event that carries the release.
- **Two kernels over one set can be combined** (CFC §14.3.2). A policy's rule
  set names one kernel.
- **Wall-clock time** is outside the work label, as for every computation.

## What a reviewer of a kernel checks

Trust is assumed, and this is the content of the assumption: what "this
kernel may release" has to mean for the rules above to be safe.

1. The policy's rule set contains only the rule guarded by this kernel and
   its writer's witness.
2. The kernel is deterministic, with no dependence on order or time. Its
   result when its grant runs out is its void value.
3. It returns one value from a small closed set.
4. It is safe for every value of each public argument, and no sequence of
   calls with different arguments reveals more than the policy intends.
5. It enforces its own floor, and counts distinct senders, not rows.
6. The writer records the sender from the event and writes nothing else into
   the sealed row that the kernel trusts.
7. Every field the kernel reads, as the plan records them, is one it is meant
   to release from, and every other field sealed under the policy is too.

The review covers the kernel's call graph in that executable.

## Classification

| Item | Kind |
| --- | --- |
| Supplying endorsed operations from configuration; naming them in a test | Host arrangement |
| A kernel that reads, and the deferred check | Ruling |
| The verifier's checks at a kernel's call | Ruling, then a verifier check |
| A kernel's own grant, its void result on a fault, and public work | Ruling, changing LABEL-34 for a kernel's call |
| A record of each kernel call | Ruling |
| A blind keyed upsert; a kernel over a large relation | Engine work, after the rulings |

## Acceptance

Each is a `cf test` from pattern source, with the operations named in the
test.

- Threshold: three writers file; a reader sees the bucket; with two, the void
  value. No principal, the owner included, reads a row or the row count.
- A member who files the same signal many times changes nothing and learns
  nothing from whether a filing succeeds.
- Audience: a session with the role sees the reduced value; one without is
  refused; neither reads the sealed data.
- A kernel given a state other than the calling handler's own is refused, and
  a function that writes, sends or reads the time is not accepted as a kernel.
- A row written by any other handler is not released.
- A kernel that exhausts its grant yields its void value, and the event
  reports the same work as one that did not.
- A write that leaves the result unchanged sends a reader nothing.
- The same tests with the operations not named: every release refused.

## Questions

1. May an endorsed kernel read stored fields itself, with the clearance check
   for those reads deferred to its return and applied to the exchanged
   result? Is that an acceptable exception to clearance at a stored read?
2. Is the kernel's own grant with a void result the right treatment of work
   and faults, given LABEL-34?
3. Should a kernel run only where its result is written, as proposed, or also
   in a reader's view?
4. Is naming the writer's witness in the rule the right input requirement,
   now that the kernel and not its caller chooses what is read?
5. Is a relation with sealed existence and order, keyed by sender, the right
   storage for a threshold?
