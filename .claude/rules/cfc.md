---
paths:
  - "runtime/core/kernel/src/**"
  - "runtime/core/store/src/labels/**"
  - "runtime/runner/src/cfc/**"
  - "runtime/runner/src/cfc.ts"
  - "runtime/runner/test/cfc*.test.ts"
  - "runtime/runner/test/cfc/**"
  - "runtime/memory/v2/cfc-*.ts"
  - "runtime/memory/v2/envelope-admission.ts"
  - "runtime/memory/test/v2-cfc-*.test.ts"
  - "runtime/memory/test/v2-envelope-admission.test.ts"
  - "runtime/html/src/worker/reconciler.ts"
  - "runtime/html/src/worker/display-fit.ts"
  - "runtime/html/src/worker/display-fit-atoms.ts"
  - "runtime/runtime-client/src/backends/host-read-gate.ts"
  - "runtime/cf-harness/src/cfc-*.ts"
  - "runtime/cf-harness/src/contracts/cfc-*.ts"
  - "runtime/cf-harness/src/sandbox/runsc-cfc-result.ts"
  - "runtime/cf-harness/console/display-ceiling.ts"
  - "docs/specs/cfc-*.md"
---

# Changing Contextual Flow Control

Contextual Flow Control is specified outside this repository, in
`commonfabric/specs` under `cfc/`, and the code you are about to change is held
to it. Read `docs/development/cfc-spec-correspondence.md` in this repository
before the first edit: it says how to find the governing section, how to
classify the change (host arrangement, conforming implementation, or semantic
gap), that a semantic gap opens a specs pull request before code lands here,
and how a gap or a migrated change-list entry is filed as one. The specs
repository is private and this one is public, so you may not be able to read
it; the document's section "Without access to the specification" says what to
do then.

`deno task check-cfc-correspondence` reads the specification snapshot at
`runtime/runner/src/cfc/kernel/spec-snapshot.json` and fails on: a `§`
citation in `runtime/runner/src/cfc/`, `runtime/runner/src/cfc.ts` or the
memory package's CFC sources naming
a section it does not list, unless the task's `EXEMPTIONS` table names that
file, citation and reason; a function exported under
`runtime/runner/src/cfc/kernel/` without a `@spec` header, with a hash the
snapshot does not record, or with a value import from outside the kernel
(type-only imports are free; a constant a kernel function needs is declared
inside the kernel); a critical pseudocode function in the snapshot that no manifest row or
companion entry in `runtime/runner/src/cfc/kernel/manifest.ts` covers, or a
row the snapshot or the kernel contradicts; a `missing` row's `decidedToday`
symbol its file no longer declares; and more than forty `SPEC-PENDING`
markers in the governed source files (the Rust kernel and label store, the runner CFC sources and tests, the
memory package's CFC sources and their test, the three html worker modules,
the host read gate, the harness's CFC sources), or one naming no specs pull request. The Rust decision modules under `runtime/core/kernel/src/decisions/` carry the same pinned function headers. Citations in documents are not checked. `deno task
cfc-spec-snapshot` regenerates the snapshot from a specs checkout, and the
manifest row is what you update when a critical function moves into the
kernel.
