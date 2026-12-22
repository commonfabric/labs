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
correctly; this pattern can declassify this data to this user", refined in the
10-07 record: the release is a policy principal, and the audience is a list
held in a cell. A pattern declares an exchange rule guarded by `TransformedBy`
of one exported function, called the _kernel_ here, and data sealed under that
policy leaves only as that function's output.

The compiled language accepts the declaration and the engine carries most of
the machinery. Two separate things are missing.

1. **Trust.** The verifier honors a kernel only after a host measurement of
   that exact executable and operation. Neither the directory server nor
   `cf test` supplies one
   ([module exchange declarations](../../runtime/core/compiler/README.md#module-exchange-declarations)).
2. **Execution.** The executor checks clearance at a stored read and tracks
   the read's effect on control and work, and a later call cannot authorize
   that read or erase those dependencies. A kernel over sealed rows therefore
   releases nothing: the rows are refused before it runs, and a result it does
   produce is joined again with the caller's control label and the run's work
   label, both of which carry the sealed input.

This plan separates what can be built as a host arrangement from what needs a
ruling in `commonfabric/specs` first, and proposes a small first step. It is
written to be corrected.

## What is already settled

These are taken as given, with where each is stated.

| Point | Source |
| --- | --- |
| A person delegates to verifiers; a verifier's signed statement binds exact code to a concept; each person evaluates their own closure | CFC §4.8.2, §4.8.3, §4.8.9 |
| A deployment-wide default delegation, and signed statements about reviewed code that travel with the data, are both interim and fine for now | 10-07 record |
| No chains of delegation from one verifier to another, kept as interim | 10-07 record, C1 |
| An owner's data carries "I own this" conjoined with "this policy owns this", and a module policy rewrites only its own clause | 10-07 record; CFC §5.3.2 |
| A declassifier needs integrity on the data it releases | 10-07 record, gap 4; specs#51 |
| A new concept registry is deferred | 10-07 record, gap 7 |
| The compiler is not trusted; the verifier in the core is | D16 |
| A statement by hash whose issuer named nobody for successions holds for its plan alone | FOLLOW-38 |
| A rule runs as a stated principal or as its writer, and that principal is checked for access at each firing | VIEW-90, VIEW-67 |
| Protected computations need to preserve the read, control, work and commit rules | The CFC owner's port notes for the exchange examples |

## Part 1. A first step: a deployment's reviewed kernels

This part is a host arrangement over
[`endorse_operations`](../../runtime/core/verify/src/plan.rs), plus one record
whose shape needs a ruling. It makes a kernel over a caller's own arguments
work, which is the case the engine's test already covers. It does not make
either motivating case work; Part 2 is needed for that.

### What is vouched for

A kernel is one exported, effect-free function of the module that declares the
policy. A statement names:

| Part | Why |
| --- | --- |
| The executable's plan hash | The measurement holds only for this executable. |
| The operation's measurement | It covers the module identity, the export's symbol, its slot and that one function's compiled body ([`transformation_binding`](../../runtime/core/ir/src/plan/codec.rs)). |
| The policy digest (CFC §4.3.6) | It fixes the rules the kernel discharges. |
| The module identity and symbol | For the reviewer and the audit record. |

The measurement does not cover functions the kernel calls. Those are pinned by
the plan hash alone, so a reviewer reviews the kernel's whole call graph in
that executable.

Because of D16, a statement about source alone proves nothing about a plan.
The reviewer compiles the reviewed source and signs what came out. CFC §4.3.6
speaks of a trusted compiler lowering each declaration; how that sits with D16
is [question 1](#for-berni).

The verifier names nobody for successions, so the statement holds for its plan
alone (FOLLOW-38). A new release of the pattern needs a new statement.

### The record

A signed statement in the form of CFC §4.8.2: `concrete` is the parts above,
`verifier` is the signer, and `scope.validUntil` bounds it. It is a new record
modeled on the signed plan endorsement
([`PlanEndorsement`](../../runtime/core/exec/src/upgrade/succession/trust.rs)),
which has no expiry or measurement and is itself pending LABEL-97. It is a
COSE_Sign1 by the verifier's key (IDENT-1).

The record is new, so it need not inherit today's hashes. It carries SHA-384
digests of the plan bytes and of the measured body beside the existing SHA-256
values, and the host checks both. A pattern author controls both inputs to a
collision, so a long-lived third-party signature over a 256-bit hash alone
would be a new weakness. Verifier keys are ML-DSA-65 as IDENT-1 has it, which
is below the ML-DSA-87 baseline; `validUntil` is kept short for that reason,
and the gap is recorded.

### Where trust comes from in this step

The operator names one verifier in `creation.json` and lists its statements.
At installation the host checks each statement's signature, expiry and
revocation, recomputes the measurement, and endorses the operations that
match. This is the deployment default of the 10-07 record. It trusts the
operator and that verifier with every release on the server, and this plan
says so plainly: in this step nobody else's trust is consulted.

CFC §5.7.2 requires trust statements in deployment configuration to be inside
what attestation measures. `creation.json` is not measured today. That is a
recorded gap of this step.

Validity is checked at each release, not once at startup, so an expired or
revoked statement stops releasing on a running server.

In a test, `cf test` creates a verifier principal, signs a statement for the
compiled kernel, and names that verifier as the test deployment's default. A
test without a statement sees every release refused, as today. There is no
switch that endorses everything.

### What a statement asserts

A reviewer who signs is asserting, for this executable:

1. The policy's rule set contains only rules guarded by this kernel.
2. The kernel is total and deterministic: no data-dependent failure, and no
   dependence on row order or time.
3. It takes no parameter that selects what it computes over.
4. It returns one closed value, the same for every viewer.
5. Every call site in the executable passes it what the review assumed, and
   every field sealed under the policy is one it is meant to release.
6. Its handling of duplicates and retractions, and what repeated releases
   reveal together.

Item 5 is checkable because the plan hash is signed. It is the only protection
in this step against a caller that feeds the kernel a chosen subset or a
stand-in. Part 2 replaces it with an engine check.

## Part 2. What the two cases need, as questions

Each item here changes what CFC decides. Under
[the correspondence procedure](../development/cfc-spec-correspondence.md) each
is a semantic gap that goes to `commonfabric/specs` as a ruling, with its
proof, before any code. This plan does not state the rules; it states what the
cases need and where the difficulty is.

### 2.1 A protected computation

For the threshold case a kernel has to compute over rows that no session is
cleared for. Running it as a rule of the space does not help by itself: the
rule's principal is checked for access at each firing (VIEW-67), and a firing
carries the label of what triggered it (VIEW-68).

So the case needs an exception to rules this plan otherwise keeps, and it is
better to name the exception than to describe it as fitting inside them. An
endorsed kernel's call would be a region in which:

- its arguments may be sealed values that the session could not read;
- the control and work labels accumulated inside the call are exchanged with
  the result, and only the remainder joins the caller's;
- the caller's own control and work are untouched, as today.

Whether any such region is acceptable is [question 2](#for-berni). If it is,
these follow.

- **Complete input.** The caller builds the argument, so a rule that names
  only the kernel releases whatever it is fed: one person's row, or a stand-in
  built from one victim's value. The release rule has to require an
  engine-minted witness that the argument is the complete scan of a named
  relation and field, grouped by a declared key. This is the input integrity
  of specs#51 and of
  [argument input requirements](cfc-argument-input-requirements.md), and for
  this case it cannot come later.
- **Work.** The row count is itself what a threshold protects, and reading
  _n_ rows costs _n_. The kernel needs its own fuel grant, independent of what
  the caller has left, and a charge padded to a public bucket. Releasing the
  kernel's true running time with its result is the alternative, and it leaks
  below the floor (CFC §14.3.6, §9.6).
- **Existence.** A row's existence, key and author need the same seal as its
  value, or the count is readable without the kernel.

### 2.2 Whose trust governs another person's row

CFC §5.7.5 evaluates a release against the acting principal's trust set, "or
explicit multi-party policy". The 10-07 route protects an owner's data by
conjoining the owner's clause with the policy's, and a kernel rewrites only
the policy's clause. For a release to an audience that is the answer.

For a threshold over many people's rows it is not obviously enough. A result
that still carried each writer's clause would be readable by nobody, so those
rows are sealed under the policy alone, and what a writer accepted when they
filed is not recorded anywhere. The engine's witness names the module and
symbol, not the executable. An owner can then upgrade to another executable
built from the same source, have it endorsed under the deployment default, and
release rows that were sealed under the earlier one.

What the case seems to need is for the seal to record the measurement the
writer accepted, and for the witness to carry the measurement that ran, so
that only the accepted executable discharges the seal. Whether that is the
explicit multi-party policy §5.7.5 allows for, and what the label is, is
[question 3](#for-berni).

Once a seal records what its writer accepted, a person's own verifier
delegations can decide which kernels they will file under. Until then personal
trust could only refuse a release, never admit one, because the witness is
minted per installed plan and not per person.

### 2.3 Limits to state whatever is ruled

- A floor of three protects nobody from whoever controls membership. Two
  planted rows make the release appear exactly when the third person files.
  "Distinct people" has to mean root principals, and the limit against a
  space's owner is stated to the person filing.
- A count released on every change names the filer by timing. The kernel
  releases a threshold or a coarse bucket, on a schedule and not per write. A
  fixed threshold is used, as the 10-07 record has it until a secret a
  declassifier alone can read exists.
- Revocation stops further releases. It does not recall a value already
  released.

## Part 3. A person's own trust, and chains

Alex's intended end state is that these are of a piece: a person says whom
they trust, that party says whom it trusts, and that party vouches for code.
The same closure would say which connectors and skills a person accepts.
[Reviewed skills](reviewed-skills.md) and
[the bridge plan](skills-and-mcp-bridges.md) already propose §4.8 statements
and delegations for those, with the same deployment default in the interim.

Two parts of that end state are open and are not proposed for building now.

- **A person's delegations.** CFC §4.8.3 defines the record. Where it is
  stored and the reviewed surface that writes it do not exist in the row
  runtime. A person's own delegations would replace the deployment default
  for that person unless they include it. Delegations need a scope narrower
  than one concept, by policy digest or family, so that accepting a verifier
  for tallies is not accepting it for every release.
- **Chains.** The 10-07 record keeps "no delegation chains" as interim,
  because a chain needs rules for narrowing scope, for combining ceilings and
  for cycles. The wanted form is "I trust this organization, it trusts this
  reviewer". A request to trust a repository, whatever it proposes, raises the
  concern recorded against address trust for write authority (top/236):
  whoever takes over the address converts everyone who trusts it at once.
  Naming a principal who signs each executable narrows what must be stolen
  but does not remove that. A verifier who is also the publisher is
  self-review and would have to be shown as such.

## Classification

| Item | Kind |
| --- | --- |
| Supplying measurements from operator configuration; checking validity at release; the `cf test` declaration | Host arrangement |
| The statement's `concrete` naming an executable and a measurement, with SHA-384 digests | Ruling: record shape (question 1) |
| The protected region, the complete-scan witness, the kernel's fuel grant and padding, sealed existence | Rulings (question 2) |
| A seal that records the accepted measurement; a witness that carries it | Ruling (question 3) |
| Storage and surface for a person's delegations | Host arrangement, after its ruling |
| Delegation scope by policy; chains | Rulings, deferred |

## Acceptance for Part 1

- A `cf test` in which an endorsed kernel's result over the caller's own
  sealed argument is released, with a statement signed by the test verifier.
- The same test with no statement, a revoked one, an expired one, and one for
  another executable: every release refused.
- A statement whose SHA-384 digest does not match is refused.
- A kernel called under secret-dependent control flow in its caller releases
  nothing.

The threshold case and the audience case are the acceptance tests for Part 2
and are written when its rulings exist.

## For Berni

1. Given D16, should a statement name the executable and measurement as in
   Part 1, or is there a source-level identity the verifier in the core can
   check? How does that sit with §4.3.6's trusted compiler?
2. May a reviewed computation ever be exempt from the read, control and work
   rules inside its own call, as 2.1 describes? If so, is an engine-minted
   complete-scan witness the right input requirement, and must the kernel's
   work be padded?
3. For a release computed over many people's rows, what is the label, and is
   recording the accepted measurement in the seal the multi-party policy
   §5.7.5 intends?
4. Is Part 1 by itself useful to land now as the interim, or would you rather
   it wait for the answers to 2 and 3?
