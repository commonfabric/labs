---
paths:
  - "base/api/index.ts"
  - "base/api/schema.ts"
  - "base/data-model/src/**"
---

# The declarations a pattern compiles against

The generator in `base/static/scripts/generate-commonfabric-types.ts` inlines
the public declarations from `base/api/index.ts` into
`base/static/assets/types/commonfabric.d.ts`. After editing those declarations,
run `deno task gen-commonfabric-types` in `base/static`. In the same directory,
`deno task check-commonfabric-types` compares the generated text with the
checked-in file without writing it.
