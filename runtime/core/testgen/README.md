# Generated plans and paired states

This crate generates the inputs of the paired-worlds and differential tests in
[Verification](../../../docs/specs/compiled-row-runtime/14-verification.md#generators).
It is a library for tests and is not part of a shipped build.

- `handlers::handler` generates a plan whose handler and helper functions are
  new. Everything else in the plan is one fixed schema (`schema.rs`), which
  declares each kind of relation, binding and export that an operation can
  address. The generator tracks types, scopes, reference origins and effects, so
  every plan passes `runtime/core/verify`.
- `mutations::base` adds to such a plan the declarations a handler does not
  need, such as a view, its templates, a rule and labels. Each entry of
  `mutations::mutations` makes one change that the verifier must reject, and
  returns the rejection it expects.
- `state::pair` generates labels, policies, an actor and a viewer, then two
  states. They hold the same labels and values wherever the viewer can read.
  What is under an unreadable label can differ, down to its shape and labels.
- `case::Case` combines a plan, a pair and a fuel budget from one seed.
- `reduce::reduce` removes what a failure does not need and verifies the plan
  after every step. `render::case` prints the result.

## Tests

- `tests/plans.rs` checks that the verifier accepts generated plans, and that
  they contain every operation and exit except those in `builder::LEFT_OUT`.
- `tests/mutations.rs` applies every mutation to generated plans and compares
  each rejection with the expected one. It fails if a reason that
  `runtime/core/verify` declares has no mutation, or if a mutation finds no
  place in any of the plans. A failure names the seed and the mutation, which
  together determine the changed plan.
- `tests/paired.rs` runs each case on the reference interpreter and the
  executor. The viewer must observe the same result, fault, changes and fuel in
  both states. The two interpreters must produce the same record. A second test
  ends each run at every possible fuel limit, because where a run ends must not
  tell the viewer anything either. A third test runs handlers built around each
  operation, and requires some to complete.
- `tests/known.rs` holds one minimal case for each known difference between the
  interpreters. `tests/interpreters/compare.rs` excuses those differences in
  generated cases. A difference that is fixed fails its test in `known.rs`,
  which is the reminder to remove the excuse.

Two tests in other crates make their cases with `choices::Choices`, and also
compare two states that differ in what a reader may not see:

- `exec/tests/execution/generated_lists.rs` evaluates random list expressions
  with the shortcuts of the evaluator and without them.
- `server/tests/gesture_delivery/paired_pages.rs` sends the same events to two
  servers and compares what each sends to an open page. It also compares a page
  that stayed open with a new one, and each page with the one after a restart.

A failure names its seeds and prints reduced cases. Run from `runtime/core`:

```sh
cargo test -p commonfabric-core-testgen
# Many more cases, from another seed.
TESTGEN_FROM=1000000 TESTGEN_CASES=20000 cargo test --workspace --test paired
```

`tests/paired.rs` documents the other variables. When a generated case finds a
defect, add its reduced form to the fixed cases, because a change to the
generator changes what each seed produces.

## The number of changes

The test compares the number of changes only when the viewer can read them. A
commit joins the labels of the whole batch into every entry, so a viewer reads
all entries of a batch or none, and the test checks this for each run. The
delivered list leaves out unreadable entries and does not say how many there
were (LABEL-32, LABEL-33, CALL-15). Two runs that differ in that number are
therefore not distinguishable to the viewer.

## What is left out

- The operations in `builder::LEFT_OUT`, each with its reason.
- Library operations other than those in `builder::LIBRARY`.
- `Context::Random`, `Available` values that are still pending, scoped
  relations, and principals named by a `did:` address.
- Queries other than a scan, a filter, a text search and a nearest search. The
  host answers bound reads with generated rows.
- Direct uses of a reference that every iteration of a loop passes on unchanged.
  The generator checks such a reference with `RowResolve` first.
- A mutation for each check of the verifier (T-VERIFY-2). Several checks can
  give one reason for a rejection, and `mutations` has at least one entry for
  each reason.
- Static verdicts at sink sites (VERIFY-22).
