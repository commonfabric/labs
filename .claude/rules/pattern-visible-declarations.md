---
paths:
  - "base/api/index.ts"
  - "base/api/schema.ts"
  - "base/data-model/src/**"
---

# The declarations a pattern compiles against

`base/api/index.ts` is the whole of the `commonfabric` module's type, and
what the sandbox hands the pattern compiler is
`base/static/assets/types/commonfabric.d.ts`, generated from it by
`base/static/scripts/generate-commonfabric-types.ts`. So an edit to the
declarations takes `deno task gen-commonfabric-types` in `base/static` with
it, and `check-commonfabric-types` fails the build until it has been run. The
generator inlines the modules `index.ts` draws its declarations from rather than
following a specifier out of them, because the compiler that reads the result
resolves none.
