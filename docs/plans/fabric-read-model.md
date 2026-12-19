# Reading Fabric data

## Orientation

This proposal aligns how clients present the results of a direct read and
a verb call. [Interface and reads](../specs/compiled-row-runtime/19-interface-and-reads.md)
defines what a viewer can request. [Invocation and outcomes](../specs/compiled-row-runtime/20-invocation-and-outcomes.md)
defines when a call has an outcome.

## The model

A caller needs to know which instance produced a value, what projection
was requested, and which viewer authorized the request. Preserve a returned
reference as an address until the caller explicitly requests its target.
Resolving that address requires its own access check.

## What to verify

- Compare an empty result with an unavailable result. Preserve the
  protocol's disclosure rules when presenting either one.
- Change the projection after a call. Make clear which values came from the
  outcome and which are current reads.
- Interrupt a call after submission. Recover the outcome before retrying a
  write. Show pending status separately from the last committed result.
- Compare CLI and browser behavior under the same principal, then repeat
  after revocation.
