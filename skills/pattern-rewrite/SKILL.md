---
name: pattern-rewrite
description: Preserve a legacy pattern's view, event, and authority contracts when evaluating a rewrite for the compiled row language.
---

# Rewrite a pattern for the row runtime

The old compiler and compatibility checker walk `patterns/` and declared
connector pattern sources. The parallel
[row-patterns root](../../row-patterns/README.md) has two kinds of source.
Survey specimens exercise the authoring types and record what the originals
need. The playable sources feed the local Rust server through the compiler and
its plan verifier. Keep the original entry point available to the old runtime
while the rewrite is under evaluation.

For the language and authority contracts, start with
[Pattern language](../../docs/specs/compiled-row-runtime/02-pattern-language.md)
and
[Labels and policy](../../docs/specs/compiled-row-runtime/08-labels-and-policy.md).
Do not substitute a local role or a view's visibility for a verified profile,
space grant, or label clearance. If the original's authority depends on one of
those facts, record the gap and the owning mechanism.

Use `deno task check-row-patterns` to exercise the runnable subset. The
[compiler README](../../base/pattern-compiler/README.md) gives the independent
plain-evaluation command and describes the current lowering boundary. Static CFC
flow verdicts need the specified kernel integration. The local prototype does
not establish those verdicts. The compatibility helpers under the
`@commonfabric/pattern-language/prototype` export exist for the hosted fixture
wire format. They do not extend the language specification.

Use the [parity map](../../row-patterns/PARITY.md) to pair the original's unit
or browser assertion with the corresponding compiled behavior. Preserve what
each actor can do and see, including denial paths. Run the paired action through
both the headless API and the rendered control before calling it equivalent. A
matching plan digest preserves an installed local data contract. It does not
establish equivalence with the legacy pattern or authorize a transition of live
data.
