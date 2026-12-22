---
paths:
  - "runtime/core/**/*.rs"
  - "runtime/agent-browsing/src/**"
  - "runtime/client/src/**"
  - "base/pattern-language/test/**"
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

`deno task check-cfc-correspondence` checks the Rust kernel decisions and
harness citations against `tasks/spec-snapshot.json`. Each public decision
needs a matching pinned `@spec` header and may import only the allowed label
types. Across the paths in `GOVERNED_SOURCE` in
`tasks/check-cfc-correspondence.ts`, at most forty `SPEC-PENDING` markers
may remain. Each must name a specs pull request. Regenerate the snapshot
with `deno task cfc-spec-snapshot` from a specs checkout.
