# Trusted declassifier kernels on the compiled row runtime

Status: a proposal for review. Nothing here is built, and nothing in it is
ruled. Spec citations are to `commonfabric/specs` `cfc/` on `main`.

## Why

A pattern sometimes needs to release something computed from data that nobody
may read. Two cases drive this plan.

- **A count over many people's rows.** Each person files a signal about a
  shared entry. Nobody, the space's owners included, reads a signal. A count is
  released once three or more distinct people have filed one.
- **A release to a chosen audience.** A person's data is sealed, and one
  function releases a reduced form of it to the readers the person named.

Both are the shape the owner of CFC described: "I trust this pattern to behave
correctly; this pattern can declassify this data to this user." The pattern
declares an exchange rule guarded by `TransformedBy` of one exported function,
called the _kernel_ below, and data sealed under that policy leaves only as
that function's output.

The compiled language accepts that declaration, and the engine carries the
machinery for it. Two things are missing, and they are separate problems.

1. **Trust.** The verifier honors a kernel only after a host measurement of
   that exact executable and operation
   ([module exchange declarations](../../runtime/core/compiler/README.md#module-exchange-declarations)).
   Neither the directory server nor `cf test` supplies one. What should supply
   it is a person's own decision about whose review they accept, which is the
   same decision they make about connectors and skills.
2. **Execution.** A kernel cannot yet be handed the sealed rows, and its result
   cannot yet leave the view that called it. The executor checks clearance at a
   stored read and tracks the read's effect on control and work. Those rules
   stay. What is missing is a stated way for a kernel to run inside them.

This plan proposes an answer to the first from parts that exist, and sets out
the second as options with one recommendation. It adds as little as it can.
The [last section](#what-this-plan-adds) lists every piece that is new.

## The answer in brief

- **A person trusts reviewers, and reviewers vouch for exact code.** This is
  CFC §4.8: a signed trust statement binds a concrete code identity to a
  concept, and a signed verifier delegation says whose statements a person
  accepts for which concepts. The concept here is `trusted-declassifier`.
- **The statement names the executable, not a location.** It carries the plan
  hash and the operation's measurement, so the untrusted compiler vouches for
  nothing (D16). A repository, an address, or a lineage is never what is
  trusted.
- **The person whose data is sealed decides.** A write into a field sealed
  under a module policy is admitted only if the writer's trust closure holds a
  statement for that policy's kernel. A space's owner cannot arm a kernel over
  other people's rows by trusting it alone.
- **The first stage is a deployment default.** One operator-configured
  delegation accepted for every principal, which the owner of CFC called
  interim and fine for now. Per-person delegations follow, and chains of
  reviewers after that.
- **A kernel's own work is released with its result; the caller's is not.**
  The recommended execution rule scopes the work label to the kernel's call.

## 1. Trust

### 1.1 What is vouched for

A kernel is one exported, effect-free function of the module that declares the
policy. The engine already computes its measurement: a SHA-256 over the
module's source-closure identity, the export's symbol, its slot and its
compiled body
([`transformation_binding`](../../runtime/core/ir/src/plan/codec.rs)), checked
together with the executable's hash by
[`endorse_operations`](../../runtime/core/verify/src/plan.rs).

A trust statement for a kernel names four things.

| Part | Why it is named |
| --- | --- |
| The executable's plan hash | The measurement holds only for this executable. Functions the kernel calls are pinned by this hash alone. |
| The operation's measurement | It identifies the export and its compiled body. |
| The policy digest (CFC §4.3.6) | It fixes the rules the kernel discharges. A copy of the module under a looser rule has another digest. |
| The module identity and symbol | For the reviewer and the audit record. The engine does not rely on them. |

Because the compiler is not trusted (D16), a statement about source alone
proves nothing about a plan. The reviewer compiles the reviewed source with the
compiler they trust and signs what came out. A second reviewer can reproduce
the hash from the same source and lock.

A statement holds for its executable and for no other. A new release of the
pattern needs a new statement. Succession under LABEL-97 does not carry a
`trusted-declassifier` statement to a successor plan, because a successor can
loosen what is released. Every reviewed version stays trusted until its
statement is revoked or expires, so data sealed under an older release remains
releasable by it.

**SHA-256 here is below the CNSA 2.0 baseline** (SHA-384 or SHA-512). The
measurement, plan hash and policy digest all use it today, and this plan does
not change them. It is recorded as a gap. Signatures are ML-DSA-65 (IDENT-1),
also below the ML-DSA-87 baseline, and likewise unchanged here.

### 1.2 The records

Three signed records, each a COSE_Sign1 by a principal's key (IDENT-1).

- **Trust statement** (CFC §4.8.2). `concrete` is the four parts above,
  `implements` is the concept
  `https://commonfabric.org/cfc/concepts/trusted-declassifier`, `verifier` is
  the signer, and `scope.validUntil` bounds it. The engine already has a signed
  endorsement of a plan with issuer-only revocation
  ([`PlanEndorsement`](../../runtime/core/exec/src/upgrade/succession/trust.rs)).
  This record is that one with the measurement, the policy digest and the
  concept added.
- **Verifier delegation** (CFC §4.8.3). A person names a verifier and the
  concepts it may vouch for, with an optional ceiling on the confidentiality
  it may release. It lives in the person's home space, where only that person
  is owner (SPACE-13), and is written by a reviewed action on a system surface.
- **Revocation.** By the issuer of the record it ends, as `PlanEndorsement`
  has it today.

A statement is public data. It travels with the pattern's release so a host
that needs it has it.

### 1.3 Whose trust decides

CFC §5.7.5 requires that one principal's trust choices do not authorize the
release of another principal's data. Two checks follow.

1. **At the write that seals.** When a principal writes a value into a field
   whose label carries a module policy, the server evaluates that principal's
   trust closure (CFC §4.8.9). The write is admitted only if the closure holds
   an unrevoked, unexpired statement for a kernel of that policy in the
   installed executable. Otherwise it is refused, and nothing is sealed under a
   policy the writer does not accept.
2. **At installation.** The host endorses an operation, which is what lets the
   executor mint its witness, when the deployment's own statements cover it.
   This is the "trusted registry" of CFC §8.7.2, held as attested
   configuration.

The first check is what makes a seal mean something to the person who wrote
the row. Without it, a space's owner could install a kernel that releases
everything and trust it alone.

Later revocation stops new seals under that executable. It does not reach
values already released, and whether it should stop further releases of rows
already sealed is a [question for Berni](#for-berni).

### 1.4 Three stages

| Stage | Who is trusted | What it needs |
| --- | --- | --- |
| 1. Deployment default | One verifier the operator names in `creation.json`, accepted for every principal, with its statements listed beside it. | The records of 1.2, the installation check, and a way for `cf test` to declare a verifier and sign a statement inside a test. |
| 2. A person's own delegations | Verifiers the person named in their home space, as well as or instead of the default. | The delegation record, the reviewed action that writes it, and the check at the sealing write. |
| 3. Chains of reviewers | A verifier names another verifier for a narrower scope. | A ruling on chains. See 1.5. |

Stage 1 is the arrangement the old runtime ran and the owner of CFC accepted
as interim. It follows the pattern of `endorsed_plans` for reviewed actions:
operator configuration, read at startup, naming exact hashes.

In a test, `cf test` creates a verifier principal, signs a statement for the
compiled kernel, and installs the delegation. A test without that statement
sees every release refused, as today. There is no switch that endorses
everything.

### 1.5 Chains, and "trust this repository"

The wanted end state is: a person trusts an organization, the organization
trusts a reviewer, and the reviewer vouches for code. CFC §4.8 has the first
and last link and no link between verifiers. This plan proposes the middle
link with the rules the identity chains already use (IDENT-7).

- A verifier delegation may be issued by a verifier, to another verifier.
- Each link narrows: its concepts are a subset of the link above it, and its
  confidentiality ceiling is no higher.
- A chain has at most four links.
- Any link's issuer can revoke that link, which cuts everything below it.
- A person's closure is the set of statements reachable from their own
  delegations. Cycles add nothing to a set.

"I trust this repository, whatever it proposes" is not offered. Trust in an
address was considered for write authority and set aside: whoever takes over
the address converts everyone who trusts it at once. The same request is met
by the last link naming a principal, such as the key that signs a lineage's
releases, who then signs a statement for each executable. A signature on a
release is not such a statement (FOLLOW-8).

A chain still concentrates risk in whoever sits at its top. Scope, expiry and
revocation bound it; they do not remove it.

### 1.6 One mechanism with connectors and skills

[Reviewed skills](reviewed-skills.md) and
[the bridge plan](skills-and-mcp-bridges.md) already propose §4.8 statements
and delegations for skill text and connector sets, with a deployment default
in the interim. This plan uses the same records and the same closure.
The concept differs, and a delegation names which concepts it covers, so a
person can accept an organization's connectors without accepting its
declassifiers.

## 2. Execution

These are the rules that stay.

- Clearance is checked at a stored read, and a later call cannot authorize
  that read.
- A kernel cannot clear its caller's control flow.
- A kernel is effect-free and takes immutable arguments with no aliases.

A kernel that counts sealed rows needs two things those rules do not yet say.

### 2.1 How the sealed rows reach the kernel

The kernel has to be handed rows that the calling session is not cleared for.
Two candidate rules.

- **A. Pass without observing.** A view may pass a sealed field to an endorsed
  operation as an argument without reading it. The value keeps its label and
  the view never inspects it. Whether the query path already behaves this way
  for scanned rows is unverified and needs a test either way.
- **B. A derived field owned by the space.** The kernel runs as a rule of the
  space, not in any viewer's session, and writes its result to a stored field.
  The release happens once, at that write, and viewers read an ordinary field.

Recommended: **B** for an aggregate, because the release happens once per
change, not once per viewer, which also bounds repeated probing (CFC §14.3.8).
It needs a ruling on what clearance a rule of the space runs with. **A** is
the smaller change and fits a release to a named audience.

### 2.2 How the result leaves

Today every operand the kernel touches joins one work label for the whole run
([`observe`](../../runtime/core/exec/src/runtime/machine.rs)). The result's
label is released by the rule, and the run is then refused because its work
label still carries the sealed input.

Recommended rule: **the work done inside an endorsed operation's call is
labeled by that operation's released result, and the caller's own work is
unchanged.** The executor keeps a separate work label for the duration of the
call, applies the same exchange to it that it applies to the result, and joins
what remains into the caller's. The caller's control flow and the caller's own
work are still not cleared by the kernel.

This releases how long the kernel ran on its input. That is why "total, with
no data-dependent failure, and work that depends only on what the result
reveals" is on the review checklist below. The alternative is to charge a
kernel a fixed amount of work for a given row count, which removes the channel
and costs padding.

### 2.3 What a reviewer checks

A statement that code implements `trusted-declassifier` asserts all of these.
They are carried over from the old runtime's checklist.

1. The policy's rule set contains only rules guarded by this kernel.
2. The kernel is total: no data-dependent failure, abort or log.
3. It takes no parameter that selects what it computes over. It reads the
   whole sealed set.
4. It returns one closed value: a count, a threshold result, or a member of a
   small fixed set. Numbers are quantized.
5. It enforces its own floor, such as three distinct people.
6. Its work depends only on public quantities and its result.

A rule that names only the kernel releases whatever the kernel is fed. Binding
the release to where the inputs came from is
[its own plan](cfc-argument-input-requirements.md) and is not repeated here.
Until it lands, a kernel is safe only where the sealed field accepts writes
from one declared handler.

## What this plan adds

Reused as it stands: the measurement and `endorse_operations`, the signed plan
endorsement and its revocation, the kernel's trust-closure types, identity and
delegation records, the home space, the exchange rule forms that compile, and
operator configuration read at startup.

New, and each needs a ruling before it is built:

1. The `trusted-declassifier` concept and its checklist.
2. A trust statement that names an operation's measurement and policy digest.
3. A deployment-default delegation for the row server.
4. The check of the writer's closure at a sealing write.
5. A person's verifier delegations in their home space.
6. Verifier-to-verifier links.
7. A work label scoped to an endorsed call.
8. One of the two ways to hand a kernel sealed rows.

Items 1 to 3 and 7 are enough for a kernel over the caller's own arguments
under a deployment default. Item 8 is needed for a count over many people's
rows. Items 4 to 6 are what make the trust a person's own.

## Acceptance

- A `cf test` in which a space reader reads a kernel's released result and is
  refused the sealed input, with a statement signed by a test verifier.
- The same test with no statement, a revoked statement, an expired statement,
  and a statement for another executable: every release refused.
- A count over rows written by several principals: void below three distinct
  people, a number at three, and no principal reads another's row.
- A principal whose closure lacks the statement is refused the sealing write.
- A kernel called under secret-dependent control flow in its caller releases
  nothing.

## For Berni

1. Is §4.8, with the concept `trusted-declassifier`, the right home for this,
   or does the flat registry of §8.7.2 stay separate from verifier trust?
2. Given D16, should a statement name the executable and measurement as in
   1.1, or is there a source-level identity the verifier can check?
3. Is the check at the sealing write (1.3) the right place for the writer's
   trust, and should revocation stop further releases of rows already sealed?
4. Are narrowing chains of at most four links acceptable, and does your
   objection to trusting an address extend to a principal at the end of one?
5. May the work inside an endorsed call be released with its result (2.2), or
   must a kernel's work be padded?
6. What clearance does a rule of the space run with (2.1 B), and may a view
   pass a sealed value it does not observe (2.1 A)?
7. Does a `trusted-declassifier` statement ever carry to a successor plan?
