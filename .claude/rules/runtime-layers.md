---
paths:
  - "docs/specs/compiled-row-runtime/**"
  - "base/pattern-language/**"
  - "runtime/core/**/*.rs"
  - "runtime/client/src/**"
  - "runtime/fuse/**"
  - "runtime/shell/src/**"
  - "runtime/lib-shell/src/**"
  - "runtime/ui/src/**"
---

# Checks, refusals and layers in the runtime

Labels and trusted UI that patterns declare protect people. The rest of the
runtime carries, computes and draws. Before you add, move or remove a check, a
refusal, an error reason or a label rule, read
`docs/development/runtime-layers.md`. Read it too before you treat another space,
another server, an agent's session or one particular pattern differently.

Two parts are easy to miss:

- "Reasons for a restriction that do not hold" lists the thoughts that usually
  come before a restriction that has to be removed later.
- "Not allowed" (`ReasonClass::Policy`) is for a decision of the kernel. An ended
  session, a missing feature, a busy space and an unreachable server have reasons
  of their own.
